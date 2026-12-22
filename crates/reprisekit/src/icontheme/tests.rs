use super::cache::{HIT_CAP, MISS_CAP};
use super::*;
use crate::raster::Canvas;
use std::fs;

/// At 200% text an icon the theme had only at 16 px for a 32 px slot draws at 32 px, a 48 px
/// one for a 64 px slot at 64 px; at 100%, or when it already fits, it is kept.
#[test]
fn a_smaller_icon_grows_with_the_text_up_to_its_slot() {
    use crate::theme::TextUnits;
    let two = TextUnits::new(22, 11);
    let side = |w: u32, want: i32, u: TextUnits| grown_icon(Canvas::new(w, w), want, u).width;
    assert_eq!(side(16, 32, two), 32);
    assert_eq!(side(48, 64, two), 64);
    assert_eq!(side(64, 64, two), 64);
    assert_eq!(side(16, 32, TextUnits::ONE), 16);
}

/// A fresh empty directory, a different one on every call so parallel tests never share
/// one; the caller removes it.
fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("reprise-icons-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A throwaway icon root with one theme; the caller removes it.
fn fixture(theme: &str, index: &str, files: &[&str]) -> PathBuf {
    let root = scratch();
    let dir = root.join(theme);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("index.theme"), index).unwrap();
    for f in files {
        let p = dir.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"").unwrap();
    }
    root
}

const INDEX: &str = "[Icon Theme]\nName=Test\nInherits=hicolor\nDirectories=16x16/apps,32x32/apps,scalable/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\nContext=Applications\n\n[32x32/apps]\nSize=32\nType=Fixed\n\n[scalable/apps]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n";

/// A theme whose index carries a byte outside UTF-8 (a Latin-1 comment) still serves its icons.
#[test]
fn an_index_with_a_latin1_byte_still_lists_its_directories() {
    let root = fixture("test", "", &["16x16/apps/present.png"]);
    let mut index = b"[Icon Theme]\nComment=Th\xe8me\n".to_vec();
    index.extend_from_slice(INDEX.as_bytes());
    fs::write(root.join("test/index.theme"), index).unwrap();
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("present", 16, 1),
        Some(root.join("test/16x16/apps/present.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

/// A lookup lists each directory once and probes the listing after: a file that appears
/// later is not seen until reload (the cache remembers misses anyway).
#[test]
fn lookups_probe_cached_listings() {
    let root = fixture("test", INDEX, &["16x16/apps/present.png"]);
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert!(t.lookup("absent", 16, 1).is_none());
    let listed = || t.listings.iter().filter(|l| l.get().is_some()).count();
    assert_eq!(listed(), t.dirs.len() + t.roots.len(), "every dir and root");
    assert_eq!(
        t.lookup("present", 16, 1),
        Some(root.join("test/16x16/apps/present.png"))
    );
    fs::write(root.join("test/16x16/apps/late.png"), b"").unwrap();
    assert!(
        t.lookup("late", 16, 1).is_none(),
        "listed before it existed"
    );
    let extra = root.join("extra");
    fs::create_dir_all(&extra).unwrap();
    assert!(
        t.lookup_with_extra("fresh", 16, 1, std::slice::from_ref(&extra))
            .is_none()
    );
    fs::write(extra.join("fresh.png"), b"").unwrap();
    assert_eq!(
        t.lookup_with_extra("fresh", 16, 1, std::slice::from_ref(&extra)),
        Some(extra.join("fresh.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

/// A listing names every entry but a directory and never stats one: a symlink is taken by
/// name even when its target is gone.
#[test]
fn listing_skips_directories_without_following_symlinks() {
    let root = fixture("test", INDEX, &["16x16/apps/plain.png"]);
    let dir = root.join("test/16x16/apps");
    std::os::unix::fs::symlink("plain.png", dir.join("link.png")).unwrap();
    std::os::unix::fs::symlink("gone.png", dir.join("dangling.png")).unwrap();
    fs::create_dir(dir.join("sub.png")).unwrap();
    let mut names: Vec<OsString> = list_files(&dir).into_iter().collect();
    names.sort();
    assert_eq!(names, ["dangling.png", "link.png", "plain.png"]);
    fs::remove_dir_all(&root).unwrap();
}

/// A root without the theme's `index.theme` still serves the directories another root's
/// index names, ahead of later roots.
#[test]
fn a_root_without_the_index_serves_the_themes_directories() {
    let system = fixture("test", INDEX, &["16x16/apps/both.png"]);
    let user = scratch();
    for f in ["test/16x16/apps/mine.png", "test/16x16/apps/both.png"] {
        let p = user.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"").unwrap();
    }
    let t = IconTheme::load("test", &[user.clone(), system.clone()]);
    assert_eq!(
        t.lookup("mine", 16, 1),
        Some(user.join("test/16x16/apps/mine.png"))
    );
    assert_eq!(
        t.lookup("both", 16, 1),
        Some(user.join("test/16x16/apps/both.png"))
    );
    fs::remove_dir_all(&user).unwrap();
    fs::remove_dir_all(&system).unwrap();
}

#[test]
fn a_repeated_key_keeps_its_last_value_and_a_repeated_directory_counts_once() {
    let index = "[Icon Theme]\nDirectories=16x16/apps,16x16/apps\n\n[16x16/apps]\nSize=32\nSize=16\nType=Fixed\n";
    let root = fixture("test", index, &[]);
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    let test: Vec<_> = t.dirs[t.groups[0].clone()].iter().map(|d| d.size).collect();
    assert_eq!(test, [16]);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn parses_directories_and_inherits() {
    let root = fixture("test", INDEX, &[]);
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(t.chain, vec!["test".to_string(), "hicolor".to_string()]);
    assert_eq!(t.dirs.len(), 3);
    let d = &t.dirs[0];
    assert_eq!(d.size, 16);
    assert_eq!(d.scale, 1);
    assert_eq!(d.kind, DirKind::Fixed);
    let s = &t.dirs[2];
    assert_eq!(s.kind, DirKind::Scalable);
    assert_eq!((s.min, s.max), (8, 512));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn exact_size_beats_closest_size() {
    let root = fixture(
        "test",
        INDEX,
        &["16x16/apps/firefox.png", "32x32/apps/firefox.png"],
    );
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("firefox", 16, 1),
        Some(root.join("test/16x16/apps/firefox.png"))
    );
    assert_eq!(
        t.lookup("firefox", 32, 1),
        Some(root.join("test/32x32/apps/firefox.png"))
    );
    // Both the 16 and 32 directories are at distance 8; 32x32 wins because it scales down.
    assert_eq!(
        t.lookup("firefox", 24, 1),
        Some(root.join("test/32x32/apps/firefox.png"))
    );
    // Each size keeps its own search order once the others have been asked.
    assert_eq!(
        t.lookup("firefox", 16, 1),
        Some(root.join("test/16x16/apps/firefox.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_far_bigger_icon_beats_a_near_smaller_one() {
    let root = fixture(
        "test",
        "[Icon Theme]\nName=Test\nDirectories=16x16/apps,128x128/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n\n[128x128/apps]\nSize=128\nType=Fixed\n",
        &["16x16/apps/net.png", "128x128/apps/net.png"],
    );
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("net", 32, 1),
        Some(root.join("test/128x128/apps/net.png"))
    );
    // Nothing bigger: the nearest smaller one still serves.
    assert_eq!(
        t.lookup("net", 200, 1),
        Some(root.join("test/128x128/apps/net.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn scalable_dir_matches_any_size_in_range() {
    let root = fixture("test", INDEX, &["scalable/apps/gimp.svg"]);
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("gimp", 16, 1),
        Some(root.join("test/scalable/apps/gimp.svg"))
    );
    assert_eq!(
        t.lookup("gimp", 512, 1),
        Some(root.join("test/scalable/apps/gimp.svg"))
    );
    assert_eq!(t.lookup("nope", 16, 1), None);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn png_beats_svg_in_the_same_directory() {
    let root = fixture("test", INDEX, &["16x16/apps/a.svg", "16x16/apps/a.png"]);
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("a", 16, 1),
        Some(root.join("test/16x16/apps/a.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn scale_two_prefers_scaled_directory() {
    let index = "[Icon Theme]\nName=T\nDirectories=16x16/apps,16x16@2/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n\n[16x16@2/apps]\nSize=16\nScale=2\nType=Fixed\n";
    let root = fixture("test", index, &["16x16/apps/x.png", "16x16@2/apps/x.png"]);
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("x", 16, 2),
        Some(root.join("test/16x16@2/apps/x.png"))
    );
    assert_eq!(
        t.lookup("x", 16, 1),
        Some(root.join("test/16x16/apps/x.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn themed_larger_icon_beats_inherited_exact_size() {
    // "test" has only a 22x22 dir but inherits "hicolor" with an exact 16x16 dir: the pass
    // finishes in "test" first, so 22x22 wins.
    let root = scratch();
    let test_index = "[Icon Theme]\nName=Test\nInherits=hicolor\nDirectories=22x22/apps\n\n[22x22/apps]\nSize=22\nType=Fixed\n";
    let hicolor_index =
        "[Icon Theme]\nName=Hicolor\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n";
    for (theme, index, file) in [
        ("test", test_index, "22x22/apps/foo.png"),
        ("hicolor", hicolor_index, "16x16/apps/foo.png"),
    ] {
        let dir = root.join(theme);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.theme"), index).unwrap();
        let p = dir.join(file);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"").unwrap();
    }
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("foo", 16, 1),
        Some(root.join("test/22x22/apps/foo.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn fallback_theme_inherits_are_followed() {
    // The configured theme is a bare "hicolor"; "Adwaita" only inherits from "Legacy", so
    // the fallback pass must walk that Inherits line.
    let root = scratch();
    let hicolor_index =
        "[Icon Theme]\nName=Hicolor\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n";
    let adwaita_index = "[Icon Theme]\nName=Adwaita\nInherits=Legacy,hicolor\nDirectories=symbolic/apps\n\n[symbolic/apps]\nSize=16\nType=Fixed\n";
    let legacy_index = "[Icon Theme]\nName=Legacy\nInherits=hicolor\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n";
    for (theme, index, file) in [
        ("hicolor", hicolor_index, None),
        ("Adwaita", adwaita_index, None),
        ("Legacy", legacy_index, Some("16x16/apps/system-run.png")),
    ] {
        let dir = root.join(theme);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.theme"), index).unwrap();
        if let Some(file) = file {
            let p = dir.join(file);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"").unwrap();
        }
    }
    let t = IconTheme::load("hicolor", std::slice::from_ref(&root));
    assert_eq!(
        t.chain,
        vec![
            "hicolor".to_string(),
            "Adwaita".to_string(),
            "Legacy".to_string()
        ]
    );
    assert_eq!(
        t.lookup("system-run", 16, 1),
        Some(root.join("Legacy/16x16/apps/system-run.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn toolkits_get_the_configured_theme_when_installed_else_adwaita_never_a_missing_one() {
    let root = fixture("Papirus", INDEX, &[]);
    let toolkit = |name: &str| {
        IconTheme::load(name, std::slice::from_ref(&root))
            .toolkit_theme()
            .to_string()
    };
    assert_eq!(toolkit("hicolor"), "hicolor", "with nothing else installed");
    fs::create_dir_all(root.join("Adwaita")).unwrap();
    fs::write(
        root.join("Adwaita/index.theme"),
        INDEX.replace("Name=Test", "Name=Adwaita"),
    )
    .unwrap();
    assert_eq!(toolkit("Papirus"), "Papirus");
    assert_eq!(toolkit("Missing"), "Adwaita");
    assert_eq!(toolkit("hicolor"), "Adwaita");
    assert_eq!(toolkit(""), "Adwaita");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn falls_back_to_bare_file_in_root() {
    let root = fixture("test", INDEX, &[]);
    fs::write(root.join("bare.png"), b"").unwrap();
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(t.lookup("bare", 16, 1), Some(root.join("bare.png")));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn extra_roots_are_consulted_first() {
    let root = fixture("test", INDEX, &["16x16/apps/tray.png"]);
    let extra = root.join("extra");
    fs::create_dir_all(&extra).unwrap();
    fs::write(extra.join("tray.png"), b"").unwrap();
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup_with_extra("tray", 16, 1, std::slice::from_ref(&extra)),
        Some(extra.join("tray.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_extra_folder_is_searched_as_a_hicolor_tree_then_flat() {
    let root = fixture("test", INDEX, &[]);
    let extra = root.join("extra");
    for f in [
        "hicolor/16x16/apps/tray.png",
        "hicolor/22x22@2/status/tray.png",
        "hicolor/48x48/status/tray.png",
        "hicolor/scalable/apps/tray.svg",
        "hicolor/16x16/apps/both.png",
        "both.png",
        "flat.svg",
    ] {
        let p = extra.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"").unwrap();
    }
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    let at = |name: &str, px: i32| {
        let found = t.lookup_with_extra(name, px, 1, std::slice::from_ref(&extra));
        found.map(|p| p.strip_prefix(&extra).unwrap().to_path_buf())
    };
    let path = |p: &str| Some(PathBuf::from(p));
    assert_eq!(at("tray", 16), path("hicolor/16x16/apps/tray.png"));
    assert_eq!(at("tray", 44), path("hicolor/22x22@2/status/tray.png"));
    assert_eq!(at("tray", 32), path("hicolor/scalable/apps/tray.svg"));
    assert_eq!(at("both", 16), path("hicolor/16x16/apps/both.png"));
    assert_eq!(at("flat", 16), path("flat.svg"));
    fs::remove_file(extra.join("hicolor/scalable/apps/tray.svg")).unwrap();
    assert_eq!(
        at("tray", 32),
        path("hicolor/22x22@2/status/tray.png"),
        "the closest bigger size"
    );
    assert_eq!(
        at("tray", 64),
        path("hicolor/48x48/status/tray.png"),
        "then the closest smaller"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_extra_tree_walk_stops_at_its_caps() {
    let listed = std::cell::RefCell::new(Vec::new());
    let list = |dir: &std::path::Path, max: usize| {
        listed.borrow_mut().push(max);
        let names: Vec<String> = match dir.strip_prefix("/x").unwrap().components().count() {
            1 => (1..=500).map(|n| format!("{n}x{n}")).collect(),
            2 => ('a'..='z').map(String::from).collect(),
            _ => vec!["tray.png".into()],
        };
        names.into_iter().map(Into::into).take(max).collect()
    };
    let mut tree = ExtraTree::new(std::path::Path::new("/x"), list);
    let files = tree.files("tray", 16);
    assert_eq!(files.len(), EXTRA_MAX_FILES);
    assert_eq!(files[0], PathBuf::from("/x/hicolor/16x16/a/tray.png"));
    tree.files("tray", 48);
    let listed = listed.borrow();
    assert_eq!(listed.len(), EXTRA_MAX_FOLDERS, "folders listed");
    assert!(listed.iter().all(|&max| max == EXTRA_MAX_ENTRIES));
}

#[test]
fn a_peer_svg_embedding_a_raster_image_is_refused() {
    const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><image width="16" height="16" href="data:image/png;base64,{DOT}"/></svg>"##
    );
    let p = tmp("embedding.svg");
    fs::write(&p, &svg).unwrap();
    assert!(decode(&p, 16).is_some(), "a theme's file");
    assert!(decode_bytes(&p, svg.as_bytes(), 16, true).is_some());
    assert!(decode_bytes(&p, svg.as_bytes(), 16, false).is_none());
    fs::remove_file(&p).unwrap();
}

/// An 8x8 baseline JPEG of #ff0000.
const RED_JPEG: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDgsLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wAARCAAIAAgDAREAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAACP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAVAQEBAAAAAAAAAAAAAAAAAAAHCf/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/ADoDFU3/2Q==";

fn base64(s: &str) -> Vec<u8> {
    let digit = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    } as u32;
    let digits: Vec<u32> = s.bytes().filter(|&c| c != b'=').map(digit).collect();
    digits
        .chunks(4)
        .flat_map(|q| {
            let n = (q.iter().enumerate()).fold(0, |n, (i, d)| n | d << (18 - 6 * i));
            n.to_be_bytes()[1..q.len()].to_vec()
        })
        .collect()
}

#[test]
fn a_jpeg_icon_file_decodes_by_its_content_and_a_named_one_by_path() {
    let p = tmp("launcher.jpeg");
    fs::write(&p, base64(RED_JPEG)).unwrap();
    assert!(is_icon_file(&p));
    assert!(is_icon_file(Path::new("/a/b.JPG")));
    let c = decode(&p, 16).unwrap();
    assert_eq!((c.width, c.height), (16, 16));
    let [a, r, g, b] = c.get(8, 8).to_be_bytes();
    assert!(a == 0xFF && r > 0xF0 && g < 0x10 && b < 0x10, "opaque red");
    let named_png = tmp("launcher-named.png");
    fs::write(&named_png, base64(RED_JPEG)).unwrap();
    assert!(
        decode(&named_png, 16).is_some(),
        "the content picks the decoder"
    );
    fs::write(&p, &base64(RED_JPEG)[..40]).unwrap();
    assert_eq!(decode(&p, 16), None, "a cut JPEG");
    fs::remove_file(&p).unwrap();
    fs::remove_file(&named_png).unwrap();
}

#[test]
fn missing_theme_still_has_hicolor_in_chain() {
    let root = scratch();
    let t = IconTheme::load("does-not-exist", &[root]);
    assert_eq!(
        t.chain,
        vec!["does-not-exist".to_string(), "hicolor".to_string()]
    );
    assert!(t.dirs.is_empty());
}

#[test]
fn size_matching_rules() {
    let fixed = DirEntry {
        path: PathBuf::new(),
        size: 16,
        scale: 1,
        kind: DirKind::Fixed,
        min: 16,
        max: 16,
        threshold: 2,
    };
    assert!(fixed.matches(16, 1));
    assert!(!fixed.matches(17, 1));
    assert!(!fixed.matches(16, 2));
    assert_eq!(fixed.distance(20, 1), 4);
    let thr = DirEntry {
        kind: DirKind::Threshold,
        ..fixed.clone()
    };
    assert!(thr.matches(18, 1));
    assert!(!thr.matches(19, 1));
    assert_eq!(thr.distance(19, 1), 1);
    let scalable = DirEntry {
        kind: DirKind::Scalable,
        min: 8,
        max: 64,
        ..fixed.clone()
    };
    assert!(scalable.matches(8, 1));
    assert!(scalable.matches(64, 1));
    assert!(!scalable.matches(65, 1));
    assert_eq!(scalable.distance(4, 1), 4);
    assert_eq!(scalable.distance(100, 1), 36);
}

fn png_bytes(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(rgba).unwrap();
    writer.finish().unwrap();
    out
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    fs::write(path, png_bytes(w, h, rgba)).unwrap();
}

fn tmp(name: &str) -> PathBuf {
    let dir = scratch();
    dir.join(name)
}

#[test]
fn decodes_png_and_premultiplies() {
    let p = tmp("two.png");
    // Opaque red, half-transparent green, transparent, opaque blue.
    write_png(
        &p,
        2,
        2,
        &[255, 0, 0, 255, 0, 255, 0, 128, 9, 9, 9, 0, 0, 0, 255, 255],
    );
    let c = decode(&p, 2).unwrap();
    assert_eq!((c.width, c.height), (2, 2));
    assert_eq!(c.get(0, 0), 0xFFFF_0000);
    assert_eq!(c.get(1, 0), 0x8000_8000);
    assert_eq!(c.get(0, 1), 0x0000_0000);
    assert_eq!(c.get(1, 1), 0xFF00_00FF);
    fs::remove_file(&p).unwrap();
}

#[test]
fn decodes_png_and_resamples_to_requested_size() {
    let p = tmp("four.png");
    let mut rgba = Vec::new();
    for _ in 0..16 {
        rgba.extend_from_slice(&[0, 0, 255, 255]);
    }
    write_png(&p, 4, 4, &rgba);
    let c = decode(&p, 2).unwrap();
    assert_eq!((c.width, c.height), (2, 2));
    assert_eq!(c.get(1, 1), 0xFF00_00FF);
    fs::remove_file(&p).unwrap();
}

#[test]
fn downscaling_crops_to_the_ink_first() {
    // 8x8 with a 4x4 opaque blue square in the middle: at 4 px the
    // square fills the whole icon instead of its centre 2x2.
    let p = tmp("ink-padded.png");
    let mut rgba = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            let ink = (2..6).contains(&x) && (2..6).contains(&y);
            rgba.extend_from_slice(if ink {
                &[0, 0, 255, 255]
            } else {
                &[0, 0, 0, 0]
            });
        }
    }
    write_png(&p, 8, 8, &rgba);
    let c = decode(&p, 4).unwrap();
    assert_eq!((c.width, c.height), (4, 4));
    assert!((0..4).all(|y| (0..4).all(|x| c.get(x, y) == 0xFF00_00FF)));
    fs::remove_file(&p).unwrap();

    // A wide ink (8x2 at the top of 8x8) keeps its shape: 4x1, centred.
    let p = tmp("ink-wide.png");
    let mut rgba = Vec::new();
    for y in 0..8 {
        for _ in 0..8 {
            rgba.extend_from_slice(if y < 2 {
                &[255, 0, 0, 255]
            } else {
                &[0, 0, 0, 0]
            });
        }
    }
    write_png(&p, 8, 8, &rgba);
    let c = decode(&p, 4).unwrap();
    let red_rows: Vec<i32> = (0..4).filter(|&y| c.get(0, y) == 0xFFFF_0000).collect();
    assert_eq!(red_rows, vec![1]);
    assert_eq!(c.get(3, 1), 0xFFFF_0000);
    fs::remove_file(&p).unwrap();
}

#[test]
fn decodes_svg_at_requested_size() {
    let p = tmp("rect.svg");
    fs::write(
        &p,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let c = decode(&p, 4).unwrap();
    assert_eq!((c.width, c.height), (4, 4));
    assert_eq!(c.get(2, 2), 0xFFFF_0000);
    fs::remove_file(&p).unwrap();
}

#[test]
fn an_svg_icon_drawn_only_in_text_is_no_icon() {
    const LETTERED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><text x="2" y="46" style="font-size:52px;fill:#ff5e00">X</text></svg>"##;
    let root = fixture("test", INDEX, &[]);
    put(
        &root,
        "test/scalable/apps/lettered.svg",
        LETTERED.as_bytes(),
    );
    assert_eq!(
        decode(&root.join("test/scalable/apps/lettered.svg"), 32),
        None
    );
    let cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert_eq!(
        load_icon(&cache.theme(), "lettered", 32, cache.scale()),
        None
    );
    assert!(!cache.has("lettered"), "a caller moves on to its next name");
    fs::remove_dir_all(&root).unwrap();
}

/// Icons a job loaded from the cache's theme answer `get` without a lookup; ones loaded
/// from a theme the cache no longer looks names up in are dropped.
#[test]
fn icons_put_in_from_the_caches_theme_answer_without_a_lookup() {
    let root = fixture("test", INDEX, &[]);
    let png = root.join("test/32x32/apps/app.png");
    fs::create_dir_all(png.parent().unwrap()).unwrap();
    write_png(&png, 1, 1, &[0, 0, 255, 255]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let theme = cache.theme();
    let icon = load_icon(&theme, "app", 32, cache.scale());
    assert!(icon.is_some());
    let old = Arc::new(IconTheme::load("test", std::slice::from_ref(&root)));
    cache.put_icons(&old, vec![("app".into(), 32, None)]);
    cache.put_icons(&theme, vec![("app".into(), 32, icon.clone())]);
    fs::remove_file(&png).unwrap();
    assert_eq!(cache.get("app", 32), icon);
    fs::remove_dir_all(&root).unwrap();
}

/// An icon file decoded elsewhere answers `get` without the file being read again.
#[test]
fn a_file_put_in_answers_without_reading_the_file() {
    let root = fixture("test", INDEX, &[]);
    let pic = root.join("cover.png");
    write_png(&pic, 1, 1, &[255, 0, 0, 255]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let name = pic.to_str().unwrap();
    let decoded = decode_file(&pic, 16, cache.scale());
    assert!(decoded.is_some());
    cache.put_file(name, 16, decoded.clone());
    fs::remove_file(&pic).unwrap();
    assert_eq!(cache.get(name, 16), decoded);
    assert_eq!(
        cache.get(name, 32),
        None,
        "a size not put in reads the file"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn get_unread_never_reads_a_file_and_wants_each_once() {
    let mut cache = IconCache::new(IconTheme::load("none", &[]));
    let file = "/srv/icons/app.png";
    assert_eq!(cache.get_unread(file, 16), None);
    assert_eq!(cache.get_unread(file, 16), None);
    assert_eq!(cache.get_unread(file, 32), None);
    assert_eq!(
        cache.take_wanted(),
        [(file.to_string(), 16), (file.to_string(), 32)]
    );
    assert!(cache.take_wanted().is_empty());
    cache.put_file(file, 16, Some(Canvas::new(16, 16)));
    cache.put_file(file, 32, None);
    assert_eq!(
        cache.get_unread(file, 16).map(|c| c.map(|c| c.width)),
        Some(Some(16))
    );
    assert_eq!(
        cache.get_unread(file, 32),
        Some(None),
        "a failed decode is not tried again"
    );
    assert_eq!(cache.get_unread("no-such-name", 16), Some(None));
    assert!(cache.take_wanted().is_empty());
}

const RED_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#f00"/></svg>"##;

/// Writes `bytes` to `root`/`rel`, making its folder.
fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

/// A theme icon drawn from an SVG is never decoded by `get_unread`: it answers None, is wanted
/// once however often it is asked, and answers from the cache once `put_icons` brings it. A
/// small PNG still loads in place.
#[test]
fn get_unread_leaves_an_svg_theme_icon_to_a_job_and_takes_what_it_puts() {
    let root = fixture("test", INDEX, &["32x32/apps/small.png"]);
    put(&root, "test/scalable/apps/drawn.svg", RED_SVG.as_bytes());
    write_png(
        &root.join("test/32x32/apps/small.png"),
        1,
        1,
        &[0, 0, 255, 255],
    );
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let waits = cache.waits();
    assert_eq!(cache.get_unread("drawn", 32), None);
    assert_eq!(cache.get_unread("drawn", 32), None);
    assert_eq!(cache.waits(), waits + 2, "each pending answer counts");
    assert_eq!(cache.take_wanted(), [("drawn".to_string(), 32)]);
    assert!(cache.is_empty(), "nothing decoded");
    let small = cache.get_unread("small", 32).flatten();
    assert_eq!(small.map(|c| c.get(16, 16)), Some(0xFF00_00FF));
    assert_eq!(cache.waits(), waits + 2, "a ready answer does not count");
    let theme = cache.theme();
    let art = load_icon(&theme, "drawn", 32, cache.scale());
    assert_eq!(art.as_ref().map(|c| c.get(16, 16)), Some(0xFFFF_0000));
    cache.put_icons(&theme, vec![("drawn".into(), 32, art.clone())]);
    assert_eq!(
        cache.get_unread("drawn", 32).flatten().as_deref(),
        art.as_ref()
    );
    assert!(cache.take_wanted().is_empty());
    assert_eq!(
        cache.get_unread("drawn", 16),
        None,
        "another size is its own job"
    );
    fs::remove_dir_all(&root).unwrap();
}

/// An icon a job loaded at scale 1 lands after the cache moved to scale 2: it answers at scale 1
/// only, and scale 2 wants the name again.
#[test]
fn an_icon_loaded_for_a_scale_the_cache_left_answers_at_that_scale() {
    let root = fixture("test", INDEX, &[]);
    put(&root, "test/scalable/apps/drawn.svg", RED_SVG.as_bytes());
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert_eq!(cache.get_unread("drawn", 32), None);
    assert_eq!(cache.take_wanted(), [("drawn".to_string(), 32)]);
    let theme = cache.theme();
    let art = load_icon(&theme, "drawn", 32, 1);
    cache.set_scale(2);
    cache.put_icons_at(&theme, vec![("drawn".into(), 32, art.clone())], 1);
    assert_eq!(
        cache.get_unread("drawn", 32),
        None,
        "no scale-1 art at scale 2"
    );
    assert_eq!(cache.take_wanted(), [("drawn".to_string(), 32)]);
    cache.set_scale(1);
    assert_eq!(
        cache.get_unread("drawn", 32).flatten().as_deref(),
        art.as_ref()
    );
    fs::remove_dir_all(&root).unwrap();
}

/// A PNG past a few hundred px of file goes to a job like an SVG; `get_shared` still decodes
/// both where it is asked.
#[test]
fn get_unread_leaves_a_large_png_to_a_job_and_get_shared_still_decodes() {
    let root = fixture("test", INDEX, &[]);
    let big = root.join("test/32x32/apps/big.png");
    fs::create_dir_all(big.parent().unwrap()).unwrap();
    write_png(&big, 1, 1, &[0, 255, 0, 255]);
    let mut bytes = fs::read(&big).unwrap();
    bytes.resize(bytes.len() + (80 << 10), 0);
    fs::write(&big, bytes).unwrap();
    put(&root, "test/scalable/apps/drawn.svg", RED_SVG.as_bytes());
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert_eq!(cache.get_unread("big", 32), None);
    assert!(cache.get_shared("big", 32).is_some());
    assert!(cache.get_shared("drawn", 32).is_some());
    fs::remove_dir_all(&root).unwrap();
}

/// `has_unread` counts a name whose file is an SVG without decoding it; `has` decodes and
/// finds it broken.
#[test]
fn has_unread_counts_an_svg_without_decoding_it() {
    let root = fixture("test", INDEX, &[]);
    put(&root, "test/scalable/apps/broken.svg", b"<svg");
    let theme = || IconTheme::load("test", std::slice::from_ref(&root));
    assert!(IconCache::new(theme()).has_unread("broken"));
    assert!(!IconCache::new(theme()).has("broken"));
    assert!(!IconCache::new(theme()).has_unread("absent"));
    fs::remove_dir_all(&root).unwrap();
}

/// A name `has_unread` counted without decoding is decoded at the probe size once the host takes
/// the wanted names; one whose files decode at no size stops counting, and `take_refused` names
/// it once.
#[test]
fn a_counted_name_whose_files_never_decode_stops_counting() {
    let root = fixture("test", INDEX, &[]);
    put(&root, "test/scalable/apps/broken.svg", b"<svg");
    put(&root, "test/scalable/apps/drawn.svg", RED_SVG.as_bytes());
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert!(cache.has_unread("broken"));
    assert!(cache.has_unread("drawn"));
    let mut wanted = cache.take_wanted();
    wanted.sort();
    assert_eq!(
        wanted,
        [("broken".to_string(), 16), ("drawn".to_string(), 16)]
    );
    let theme = cache.theme();
    let art = (wanted.into_iter())
        .map(|(n, px)| {
            let icon = load_icon(&theme, &n, px, cache.scale());
            (n, px, icon)
        })
        .collect();
    cache.put_icons(&theme, art);
    assert!(!cache.has_unread("broken"));
    assert!(cache.has_unread("drawn"));
    assert_eq!(cache.take_refused(), ["broken".to_string()]);
    assert!(cache.take_refused().is_empty());
    assert!(cache.take_wanted().is_empty(), "each count is decoded once");
    fs::remove_dir_all(&root).unwrap();
}

/// A new theme forgets the names it had sent off: asked again, they are wanted again.
#[test]
fn a_new_theme_wants_its_pending_names_again() {
    let root = fixture("test", INDEX, &[]);
    put(&root, "test/scalable/apps/drawn.svg", RED_SVG.as_bytes());
    let theme = || IconTheme::load("test", std::slice::from_ref(&root));
    let mut cache = IconCache::new(theme());
    let old = cache.theme();
    assert_eq!(cache.get_unread("drawn", 32), None);
    assert_eq!(cache.take_wanted().len(), 1);
    cache.set_theme(theme());
    cache.put_icons(&old, vec![("drawn".into(), 32, Some(Canvas::new(32, 32)))]);
    assert_eq!(cache.get_unread("drawn", 32), None);
    assert_eq!(cache.take_wanted(), [("drawn".to_string(), 32)]);
    fs::remove_dir_all(&root).unwrap();
}

/// `file_put` answers only what was put in, never reading the file: a size not put in is
/// None though the file is there to decode.
#[test]
fn file_put_never_reads_the_file() {
    let root = fixture("test", INDEX, &[]);
    let pic = root.join("cover.png");
    write_png(&pic, 1, 1, &[255, 0, 0, 255]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let name = pic.to_str().unwrap();
    let decoded = decode_file(&pic, 16, cache.scale());
    cache.put_file(name, 16, decoded.clone());
    assert_eq!(
        cache.file_put(name, 16).flatten().as_deref(),
        decoded.as_ref()
    );
    assert_eq!(cache.file_put(name, 32), None);
    cache.put_file(name, 48, None);
    assert_eq!(
        cache.file_put(name, 48),
        Some(None),
        "a failed decode is kept"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_new_theme_keeps_the_icon_files_and_the_ones_still_wanted() {
    let mut cache = IconCache::new(IconTheme::load("none", &[]));
    cache.put_file("/srv/icons/kept.png", 16, Some(Canvas::new(16, 16)));
    assert_eq!(cache.get_unread("/srv/icons/late.png", 16), None);
    cache.get_shared("missing-name", 16);
    cache.set_theme(IconTheme::load("other", &[]));
    assert_eq!(cache.theme_name(), "other");
    assert!(cache.file_put("/srv/icons/kept.png", 16).is_some());
    assert_eq!(cache.len(), 1, "the theme lookups go");
    assert_eq!(
        cache.take_wanted(),
        [("/srv/icons/late.png".to_string(), 16)]
    );
}

/// A file put in and then dropped at the file cap is gone from `file_put`, and `file_drops`
/// says so; a failed decode put in is a miss and stays.
#[test]
fn a_file_dropped_at_the_file_cap_shows_in_file_drops() {
    let root = fixture("test", INDEX, &[]);
    let pic = root.join("cover.png");
    write_png(&pic, 1, 1, &[255, 0, 0, 255]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    cache.file_cap = 4;
    let name = pic.to_str().unwrap();
    cache.put_file(name, 16, decode_file(&pic, 16, cache.scale()));
    cache.put_file("/nowhere/broken.png", 16, None);
    let drops = cache.file_drops();
    for px in 17..20 {
        cache.put_file(name, px, decode_file(&pic, px, cache.scale()));
    }
    assert!(cache.file_put(name, 16).flatten().is_some());
    assert_eq!(cache.file_drops(), drops, "under the cap");
    cache.put_file(name, 20, decode_file(&pic, 20, cache.scale()));
    assert_eq!(cache.file_put(name, 16), None);
    assert_eq!(cache.file_drops(), drops + 1);
    assert_eq!(cache.file_put("/nowhere/broken.png", 16), Some(None));
    fs::remove_dir_all(&root).unwrap();
}

/// One read's files past the file cap all land, and theme lookups past the hit cap leave
/// them in place.
#[test]
fn a_read_past_the_file_cap_keeps_every_file() {
    let root = fixture("test", INDEX, &[]);
    let pic = root.join("cover.png");
    write_png(&pic, 1, 1, &[255, 0, 0, 255]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    cache.file_cap = 4;
    let name = pic.to_str().unwrap();
    let read: Vec<_> = (16..22)
        .map(|px| (name.to_string(), px, decode_file(&pic, px, cache.scale())))
        .collect();
    cache.put_files(read);
    assert!(
        (16..22).all(|px| cache.file_put(name, px).flatten().is_some()),
        "every file of the read is in"
    );
    let drops = cache.file_drops();
    let icon = Arc::new(decode_file(&pic, 16, 1).unwrap());
    for i in 0..=HIT_CAP {
        cache.insert((format!("app{i}"), 16, 1), Some(icon.clone()));
    }
    assert!((16..22).all(|px| cache.file_put(name, px).flatten().is_some()));
    assert_eq!(cache.file_drops(), drops);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn decode_rejects_missing_and_garbage() {
    assert!(decode(Path::new("/nonexistent/x.png"), 16).is_none());
    let p = tmp("garbage.png");
    fs::write(&p, b"not a png").unwrap();
    assert!(decode(&p, 16).is_none());
    let s = tmp("garbage.svg");
    fs::write(&s, b"<not xml").unwrap();
    assert!(decode(&s, 16).is_none());
    fs::remove_file(&p).unwrap();
    fs::remove_file(&s).unwrap();
}

#[test]
fn decode_picks_the_format_from_the_content() {
    let p = tmp("png-inside.svg");
    write_png(&p, 2, 2, &[0, 0, 255, 255].repeat(4));
    let c = decode(&p, 4).unwrap();
    assert_eq!(c.get(1, 1), 0xFF00_00FF);
    let s = tmp("svg-inside.png");
    fs::write(
        &s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    assert_eq!(decode(&s, 4).unwrap().get(1, 1), 0xFFFF_0000);
    fs::remove_file(&p).unwrap();
    fs::remove_file(&s).unwrap();
}

/// Fixed 24 and 48 directories plus a Scalable 16..512 one holding a PNG named `.svg`: a 16
/// px request is in the scalable range, and its file is scaled down to 16.
#[test]
fn a_size_only_the_scalable_range_covers_loads_its_file_scaled() {
    let index = "[Icon Theme]\nName=T\nDirectories=24x24/mimetypes,48x48/mimetypes,128x128/mimetypes\n\n[24x24/mimetypes]\nSize=24\nType=Fixed\n\n[48x48/mimetypes]\nSize=48\nType=Fixed\n\n[128x128/mimetypes]\nSize=128\nMinSize=16\nMaxSize=512\nType=Scalable\n";
    let root = fixture("test", index, &[]);
    let dir = root.join("test");
    for (sub, side, rgba) in [
        ("24x24/mimetypes/pic.png", 24, [255, 0, 0, 255]),
        ("48x48/mimetypes/pic.png", 48, [0, 255, 0, 255]),
        ("128x128/mimetypes/pic.svg", 128, [0, 0, 255, 255]),
    ] {
        let p = dir.join(sub);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        write_png(&p, side, side, &rgba.repeat((side * side) as usize));
    }
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    for (px, want) in [(16, 0xFF00_00FF), (24, 0xFFFF_0000), (48, 0xFF00_FF00)] {
        let c = cache
            .get("pic", px)
            .unwrap_or_else(|| panic!("pic at {px}"));
        assert_eq!(
            (c.width, c.get(px / 2, px / 2)),
            (px as u32, want),
            "{px} px"
        );
    }
    fs::remove_dir_all(&root).unwrap();
}

/// The chain runs through the theme's own parents before `hicolor`, even when `hicolor` has
/// the exact size.
#[test]
fn inherited_themes_come_before_hicolor() {
    let root = scratch();
    let test_index = "[Icon Theme]\nName=Test\nInherits=parent\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n";
    let parent_index =
        "[Icon Theme]\nName=Parent\nDirectories=32x32/apps\n\n[32x32/apps]\nSize=32\nType=Fixed\n";
    let hicolor_index =
        "[Icon Theme]\nName=Hicolor\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n";
    for (theme, index, files) in [
        ("test", test_index, &[][..]),
        ("parent", parent_index, &["32x32/apps/both.png"][..]),
        (
            "hicolor",
            hicolor_index,
            &["16x16/apps/both.png", "16x16/apps/last.png"][..],
        ),
    ] {
        let dir = root.join(theme);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.theme"), index).unwrap();
        for f in files {
            let p = dir.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"").unwrap();
        }
    }
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(t.chain, ["test", "parent", "hicolor"]);
    assert_eq!(
        t.lookup("both", 16, 1),
        Some(root.join("parent/32x32/apps/both.png"))
    );
    assert_eq!(
        t.lookup("last", 16, 1),
        Some(root.join("hicolor/16x16/apps/last.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cache_resolves_by_name_and_absolute_path_and_caches_misses() {
    let root = fixture("test", INDEX, &[]);
    let icon = root.join("test/16x16/apps/cached.png");
    fs::create_dir_all(icon.parent().unwrap()).unwrap();
    write_png(&icon, 1, 1, &[0, 255, 0, 255]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    // By name through the theme.
    let c = cache.get("cached", 16).unwrap();
    assert_eq!((c.width, c.height), (16, 16));
    assert_eq!(c.get(8, 8), 0xFF00_FF00);
    // By absolute path.
    let c = cache.get(icon.to_str().unwrap(), 8).unwrap();
    assert_eq!(c.width, 8);
    // A miss is remembered: creating the file afterwards does not change the answer.
    assert!(cache.get("late", 16).is_none());
    write_png(
        &root.join("test/16x16/apps/late.png"),
        1,
        1,
        &[0, 0, 0, 255],
    );
    assert!(cache.get("late", 16).is_none());
    // A hit is remembered too: deleting the file keeps the decoded icon.
    fs::remove_file(&icon).unwrap();
    assert!(cache.get("cached", 16).is_some());
    // Different size is a different key.
    assert!(cache.get("cached", 32).is_none());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_scaled_cache_loads_the_device_size_and_keeps_the_logical_one() {
    let root = fixture("test", INDEX, &[]);
    let dir = root.join("test");
    fs::create_dir_all(dir.join("16x16/apps")).unwrap();
    fs::create_dir_all(dir.join("32x32/apps")).unwrap();
    write_png(&dir.join("16x16/apps/app.png"), 1, 1, &[255, 0, 0, 255]);
    write_png(&dir.join("32x32/apps/app.png"), 1, 1, &[0, 255, 0, 255]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let one = cache.get("app", 16).unwrap();
    assert_eq!(
        (one.width, one.scale(), one.get(0, 0)),
        (16, 1, 0xFFFF_0000)
    );
    cache.set_scale(2);
    let two = cache.get("app", 16).unwrap();
    assert_eq!((two.width, two.height, two.scale()), (16, 16, 2));
    assert_eq!(two.device_size(), (32, 32));
    assert_eq!(two.get(0, 0), 0xFF00_FF00, "the 32 px file");
    fs::remove_dir_all(&root).unwrap();
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn png_to_canvas_names_the_size_it_refuses() {
    let p = tmp("bound.png");
    write_png(&p, 3, 2, &[0u8; 24]);
    let bytes = fs::read(&p).unwrap();
    fs::remove_file(&p).unwrap();
    assert_eq!(png_to_canvas(&bytes, 2).unwrap_err(), "refusing a 3x2 png");
    assert_eq!(png_to_canvas(&bytes, 3).unwrap().width, 3);
    assert!(
        png_to_canvas(b"not a png", 16)
            .unwrap_err()
            .starts_with("bad png header")
    );
}

#[test]
fn a_resampled_png_decode_is_the_box_average_of_the_whole_picture() {
    let (w, h) = (37u32, 23u32);
    let rgba: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [
                (x * 7) as u8,
                (y * 11) as u8,
                (x * y) as u8,
                (40 + x * 5) as u8,
            ]
        })
        .collect();
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let encode = |color, data: &[u8]| {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        out
    };
    for bytes in [
        encode(png::ColorType::Rgba, &rgba),
        encode(png::ColorType::Rgb, &rgb),
    ] {
        let whole = png_to_canvas(&bytes, 64).unwrap();
        for size in [(10, 6), (37, 4), (5, 23), (37, 23), (1, 1)] {
            let got = png_to_canvas_resampled(&bytes, 64, |_, _| size).unwrap();
            assert_eq!(
                got.pixels,
                whole.resample_box(size.0, size.1).pixels,
                "{size:?}"
            );
        }
        let grown = png_to_canvas_resampled(&bytes, 64, |_, _| (80, 50)).unwrap();
        assert_eq!((grown.width, grown.height), (w, h), "never larger");
        assert_eq!(
            png_to_canvas_resampled(&bytes, 36, |_, _| (1, 1)).unwrap_err(),
            "refusing a 37x23 png"
        );
    }
}

#[path = "interlaced_png.rs"]
mod interlaced_png;
use interlaced_png::interlaced_png;

/// A `w` x `h` RGBA picture whose channels ramp across it, the alpha down it.
fn ramp(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [
                (x * 255 / w) as u8,
                (y * 255 / h) as u8,
                ((x + y) * 255 / (w + h)) as u8,
                255 - (y * 128 / h) as u8,
            ]
        })
        .collect()
}

fn rgba_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(rgba).unwrap();
    writer.finish().unwrap();
    out
}

/// The largest difference of any channel of any pixel.
fn channel_gap(a: &Canvas, b: &Canvas) -> u32 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    (a.pixels.iter().zip(&b.pixels))
        .flat_map(|(p, q)| {
            (0..4).map(move |i| ((p >> (i * 8)) & 0xFF).abs_diff((q >> (i * 8)) & 0xFF))
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn an_interlaced_png_over_1024_px_fits_close_to_the_box_average_of_its_whole_picture() {
    for ((w, h), fit) in [
        ((2048, 1536), (32, 24)),
        ((2050, 1539), (40, 30)),
        ((1100, 1100), (500, 500)),
    ] {
        let rgba = ramp(w, h);
        let got = png_to_canvas_resampled(&interlaced_png(w, h, 4, &rgba), 4096, |_, _| fit)
            .unwrap_or_else(|e| panic!("{w}x{h}: {e}"));
        let whole = png_to_canvas_resampled(&rgba_png(w, h, &rgba), 4096, |_, _| fit).unwrap();
        let gap = channel_gap(&got, &whole);
        assert!(
            gap <= 3,
            "{w}x{h} at {fit:?}: every channel within 3 of the box average, got {gap}"
        );
    }
}

#[test]
fn an_interlaced_png_whose_needed_passes_pass_1024_px_is_refused() {
    let png = interlaced_png(1100, 1100, 4, &ramp(1100, 1100));
    assert_eq!(
        png_to_canvas_resampled(&png, 4096, |_, _| (700, 700)).unwrap_err(),
        "refusing 1100x1100 of an interlaced png"
    );
}

#[test]
fn an_interlaced_png_up_to_1024_px_keeps_its_whole_decode() {
    let (w, h) = (1024u32, 768u32);
    // Neighbours differ, so a picture from fewer passes would not match.
    let rgba: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let v = i.wrapping_mul(2_654_435_761) >> 8;
            [
                v as u8,
                (v >> 8) as u8,
                (v >> 16) as u8,
                255 - (i % 7) as u8 * 30,
            ]
        })
        .collect();
    let png = interlaced_png(w, h, 4, &rgba);
    let got = png_to_canvas_resampled(&png, 4096, |_, _| (40, 30)).unwrap();
    let whole = png_to_canvas(&png, 1024).unwrap().resample_box(40, 30);
    assert!(
        got.pixels == whole.pixels,
        "the whole picture's box average"
    );
}

#[test]
fn decode_rejects_oversized_images() {
    // A real, well-formed image past the bound.
    let wide = tmp("wide.png");
    let past = MAX_ICON_DIMENSION as usize + 1;
    write_png(&wide, past as u32, 1, &vec![255u8; past * 4]);
    assert!(decode(&wide, 16).is_none());
    fs::remove_file(&wide).unwrap();
    // A valid 1x1 file whose IHDR claims 60000x60000: rejected before a 13 GiB buffer is
    // allocated.
    let p = tmp("huge.png");
    write_png(&p, 1, 1, &[255, 0, 0, 255]);
    let mut bytes = fs::read(&p).unwrap();
    // 8 byte signature, 4 byte length, 4 byte "IHDR", then width, height.
    bytes[16..20].copy_from_slice(&60000u32.to_be_bytes());
    bytes[20..24].copy_from_slice(&60000u32.to_be_bytes());
    let crc = crc32(&bytes[12..29]);
    bytes[29..33].copy_from_slice(&crc.to_be_bytes());
    fs::write(&p, &bytes).unwrap();
    assert!(decode(&p, 16).is_none());
    fs::remove_file(&p).unwrap();
}

#[test]
fn decodes_paletted_png() {
    let p = tmp("indexed.png");
    let file = fs::File::create(&p).unwrap();
    let mut enc = png::Encoder::new(file, 1, 1);
    enc.set_color(png::ColorType::Indexed);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_palette(vec![0, 0, 255]);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&[0]).unwrap();
    drop(writer);
    let c = decode(&p, 1).unwrap();
    assert_eq!(c.get(0, 0), 0xFF00_00FF);
    fs::remove_file(&p).unwrap();
}

#[test]
fn cache_rejects_paths_that_are_not_decodable_icons() {
    let root = fixture("test", INDEX, &[]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    // An absolute path without an icon extension is refused before opening; reading
    // /dev/zero would never end.
    assert!(cache.get("/dev/zero", 16).is_none());
    // A relative path is not a theme icon name.
    assert!(cache.get("../../dev/zero", 16).is_none());
    assert!(cache.get("apps/cached.png", 16).is_none());
    fs::remove_dir_all(&root).unwrap();
}

/// A FIFO or device with an icon extension is opened but not read.
#[test]
fn decode_refuses_files_that_are_not_regular() {
    let dir = scratch();
    let fifo = dir.join("x.png");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: `c` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    assert!(decode(&fifo, 16).is_none());
    let zero = dir.join("zero.png");
    std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
    assert!(decode(&zero, 16).is_none());
    fs::remove_dir_all(&dir).unwrap();
}

/// Peer-chosen names that miss are remembered up to a cap, then dropped together; hits stay.
#[test]
fn misses_are_bounded_and_never_evict_hits() {
    let root = fixture("test", INDEX, &["32x32/apps/app.png"]);
    write_png(
        &root.join("test/32x32/apps/app.png"),
        1,
        1,
        &[255, 0, 0, 255],
    );
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert!(cache.get("app", 32).is_some());
    for i in 0..(MISS_CAP * 3) {
        assert!(cache.get(&format!("nope-{i}"), 32).is_none());
    }
    assert!(cache.len() <= MISS_CAP + 1, "{} entries", cache.len());
    assert_eq!(cache.counts.iter().sum::<usize>(), cache.len());
    assert!(cache.get("app", 32).is_some());
    fs::remove_dir_all(&root).unwrap();
}

/// `has` walks the theme once per name; the answer stays if the root vanishes.
#[test]
fn has_remembers_its_answer_per_name() {
    let root = fixture("test", INDEX, &["32x32/apps/app.png"]);
    write_png(
        &root.join("test/32x32/apps/app.png"),
        1,
        1,
        &[255, 0, 0, 255],
    );
    let cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert!(cache.has("app"));
    assert!(!cache.has("nope"));
    fs::remove_dir_all(&root).unwrap();
    assert!(cache.has("app"), "answered from memory, not the disk");
    assert!(!cache.has("nope"));
}

/// A file that fails to decode gives way to the name's next-best size, then to the next
/// theme's file; the lookup still names the best file.
#[test]
fn a_broken_file_gives_way_to_the_next_candidate() {
    let root = fixture(
        "test",
        INDEX,
        &[
            "32x32/apps/app.png",
            "32x32/apps/gone.png",
            "16x16/apps/app.png",
        ],
    );
    let (test, hicolor) = (root.join("test"), root.join("hicolor"));
    fs::write(test.join("32x32/apps/app.png"), b"not a png").unwrap();
    fs::write(test.join("32x32/apps/gone.png"), b"not a png").unwrap();
    write_png(&test.join("16x16/apps/app.png"), 1, 1, &[255, 0, 0, 255]);
    fs::create_dir_all(hicolor.join("48x48/apps")).unwrap();
    fs::write(
        hicolor.join("index.theme"),
        "[Icon Theme]\nName=Hicolor\nDirectories=48x48/apps\n\n[48x48/apps]\nSize=48\nType=Fixed\n",
    )
    .unwrap();
    write_png(
        &hicolor.join("48x48/apps/gone.png"),
        1,
        1,
        &[0, 0, 255, 255],
    );
    let theme = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        theme.lookup("app", 32, 1),
        Some(test.join("32x32/apps/app.png"))
    );
    let mut cache = IconCache::new(theme);
    assert_eq!(
        cache.get("app", 32).map(|c| c.get(16, 16)),
        Some(0xFFFF_0000)
    );
    assert_eq!(
        cache.get("gone", 32).map(|c| c.get(16, 16)),
        Some(0xFF00_00FF)
    );
    fs::remove_dir_all(&root).unwrap();
}

/// A name whose every file fails to decode is not carried, so a caller moves on to its next
/// name; one broken size among good ones still counts.
#[test]
fn has_answers_no_for_a_name_with_only_broken_files() {
    let root = fixture(
        "test",
        INDEX,
        &[
            "32x32/apps/broken.png",
            "32x32/apps/half.png",
            "16x16/apps/legacy.xpm",
        ],
    );
    let apps = root.join("test/32x32/apps");
    fs::write(apps.join("broken.png"), b"not a png").unwrap();
    fs::write(apps.join("half.png"), b"not a png").unwrap();
    write_png(
        &root.join("test/16x16/apps/half.png"),
        1,
        1,
        &[255, 0, 0, 255],
    );
    let cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert!(!cache.has("broken"));
    assert!(!cache.has("legacy"), "xpm is not decoded");
    assert!(cache.has("half"));
    fs::remove_dir_all(&root).unwrap();
}

/// The first fetch at the probe size (16 device px, or the host's) takes the image `has`
/// decoded without reading the file; other sizes still read it.
#[test]
fn a_fetch_at_the_probe_size_takes_what_has_decoded() {
    for (set, probe, other) in [(None, 16, 32), (Some(48), 48, 16)] {
        for scale in [1, 2] {
            let tag = format!("probe{probe}-{scale}");
            let root = fixture("test", INDEX, &["16x16/apps/app.png"]);
            write_png(
                &root.join("test/16x16/apps/app.png"),
                1,
                1,
                &[255, 0, 0, 255],
            );
            let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
            cache.set_scale(scale);
            if let Some(px) = set {
                cache.set_probe_px(px);
            }
            assert!(cache.has("app"));
            fs::remove_dir_all(&root).unwrap();
            let got = cache.get("app", probe / scale).expect("the probed image");
            assert_eq!(
                (got.device_size(), got.scale(), got.get(0, 0)),
                ((probe as u32, probe as u32), scale, 0xFFFF_0000),
                "{tag}"
            );
            assert!(
                cache.get("app", other).is_none(),
                "{tag}: {other} px reads the disk"
            );
        }
    }
}

/// A listing drawing one size fetches a theme icon at it alone; `draw` adds the sizes a new
/// view wants and hands the swaps, keeping the canvases already worn.
#[test]
fn a_listing_fetches_the_drawn_sizes_and_adds_a_new_views() {
    let root = fixture("test", INDEX, &["16x16/apps/app.png", "32x32/apps/app.png"]);
    for (f, px) in [("16x16/apps/app.png", 16), ("32x32/apps/app.png", 32)] {
        write_png(
            &root.join("test").join(f),
            px,
            px,
            &vec![255; (px * px * 4) as usize],
        );
    }
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let mut icons = ListingIcons::default().drawing([false, false, true, false]);
    let held = icons.get(&mut cache, "app");
    let width = |s: &ListingSizes| s.clone().map(|c| c.map(|c| c.width));
    assert_eq!(width(&held), [None, None, Some(48), None]);
    assert!(
        icons
            .draw(&mut cache, [false, false, true, false])
            .is_empty()
    );

    let swaps = icons.draw(&mut cache, [true, false, false, false]);
    assert_eq!(swaps.len(), 1);
    let (old, new) = &swaps[0];
    assert!(std::rc::Rc::ptr_eq(
        old[2].as_ref().unwrap(),
        held[2].as_ref().unwrap()
    ));
    assert_eq!(width(new), [Some(16), None, Some(48), None]);
    assert!(std::rc::Rc::ptr_eq(
        new[2].as_ref().unwrap(),
        held[2].as_ref().unwrap()
    ));
    let other = icons.get(&mut cache, "other-app");
    assert_eq!(width(&other), [Some(16), None, Some(48), None]);
    assert!(
        other[2].as_ref().unwrap().pixels
            == crate::art::standin::draw(&["other-app"], 48, 1).pixels,
        "a name the theme lacks wears Reprise's own picture"
    );
    fs::remove_dir_all(&root).unwrap();
}

/// With no theme at all, an unread listing's folder and file wear Reprise's own pictures at the
/// cache's scale instead of empty slots.
#[test]
fn an_unread_listing_without_a_theme_wears_reprises_own_pictures() {
    let root = fixture("test", INDEX, &[]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    cache.set_scale(2);
    let mut icons = ListingIcons::default().unread();
    for name in ["folder", "text-x-generic", "image-x-generic"] {
        let held = icons.get(&mut cache, name);
        for (c, px) in held.iter().zip(LISTING_PX) {
            let c = c.as_ref().expect("a picture");
            assert_eq!((c.width, c.scale()), (px as u32, 2), "{name} at {px}");
            assert!(
                c.pixels == crate::art::standin::draw(&[name], px, 2).pixels,
                "{name} at {px}"
            );
        }
    }
    assert!(!icons.waits(), "nothing to wait for");
    fs::remove_dir_all(&root).unwrap();
}

/// An unread listing wears a blank stand-in for a cold SVG, decodes nothing, and swaps in the icon
/// once a job puts it; a name whose file decodes at no size comes back for the host to pick again.
#[test]
fn an_unread_listing_wears_a_stand_in_until_its_svg_lands() {
    let root = fixture("test", INDEX, &[]);
    put(&root, "test/scalable/apps/drawn.svg", RED_SVG.as_bytes());
    put(&root, "test/scalable/apps/broken.svg", b"<svg");
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let mut icons = ListingIcons::default().unread();
    let held = icons.get(&mut cache, "drawn");
    let broken = icons.get(&mut cache, "broken");
    let blank = |s: &ListingSizes| {
        (s.iter()).all(|c| c.as_ref().is_some_and(|c| c.pixels.iter().all(|&p| p == 0)))
    };
    assert!(blank(&held) && blank(&broken), "blank stand-ins");
    assert_eq!(
        held.clone().map(|c| c.map(|c| c.width)),
        [Some(16), Some(32), Some(48), Some(94)]
    );
    assert!(icons.waits());
    assert!(cache.is_empty(), "nothing decoded");
    assert_eq!(
        icons.landed(&mut cache),
        (Vec::new(), Vec::new()),
        "nothing landed yet"
    );

    let theme = cache.theme();
    let art: Vec<_> = (cache.take_wanted().into_iter())
        .map(|(n, px)| (n.clone(), px, load_icon(&theme, &n, px, 1)))
        .collect();
    assert_eq!(art.len(), 8, "both names at four sizes");
    cache.put_icons(&theme, art);
    let (swaps, refused) = icons.landed(&mut cache);
    assert_eq!(refused, ["broken"]);
    assert!(
        !cache.has_unread("broken") && cache.has_unread("drawn"),
        "a name that landed broken no longer counts"
    );
    assert_eq!(swaps.len(), 2);
    let worn = |s: &ListingSizes| s[0].as_ref().map(std::rc::Rc::as_ptr);
    let (_, new) = (swaps.iter())
        .find(|(o, _)| worn(o) == worn(&held))
        .expect("drawn's swap from the stand-in it wore");
    assert!(
        new.iter()
            .all(|c| c.as_ref().is_some_and(|c| c.get(4, 4) == 0xFFFF_0000))
    );
    assert!(!icons.waits());
    assert_eq!(icons.landed(&mut cache), (Vec::new(), Vec::new()));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_shared_hit_is_the_cached_canvas_itself() {
    let root = fixture("test", INDEX, &["32x32/apps/app.png"]);
    write_png(
        &root.join("test/32x32/apps/app.png"),
        1,
        1,
        &[255, 0, 0, 255],
    );
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let a = cache.get_shared("app", 32).unwrap();
    let b = cache.get_shared("app", 32).unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(cache.get("app", 32).unwrap().get(0, 0), 0xFFFF_0000);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cache_keys_on_the_extra_roots_too() {
    // Two tray items publishing "app" from different IconThemePath directories must not
    // share an entry.
    let root = fixture("test", INDEX, &[]);
    let (a, b) = (root.join("a"), root.join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    write_png(&a.join("app.png"), 1, 1, &[255, 0, 0, 255]);
    write_png(&b.join("app.png"), 1, 1, &[0, 0, 255, 255]);
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let ca = cache
        .get_with_extra("app", 8, std::slice::from_ref(&a))
        .unwrap();
    let cb = cache
        .get_with_extra("app", 8, std::slice::from_ref(&b))
        .unwrap();
    assert_eq!(ca.get(4, 4), 0xFFFF_0000);
    assert_eq!(cb.get(4, 4), 0xFF00_00FF);
    fs::remove_dir_all(&root).unwrap();
}

/// `theme` reading every size directory from disk, as without any `icon-theme.cache`.
fn listing_only(theme: IconTheme) -> IconTheme {
    for home in &theme.homes {
        assert!(home.state.set(HomeState::Direct).is_ok());
    }
    theme
}

/// Writes `theme_dir/icon-theme.cache` as `gtk-update-icon-cache` would: every directory
/// below it holding a regular `.png`, `.svg` or `.xpm` file, symlinks followed.
fn write_cache(theme_dir: &Path) {
    use std::collections::BTreeMap;
    let mut dirs: Vec<String> = Vec::new();
    let mut icons: BTreeMap<String, Vec<(u16, u16)>> = BTreeMap::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(rel) = pending.pop() {
        let mut found: BTreeMap<String, u16> = BTreeMap::new();
        for entry in fs::read_dir(theme_dir.join(&rel)).unwrap() {
            let file = entry.unwrap().file_name().into_string().unwrap();
            let path = theme_dir.join(&rel).join(&file);
            if path.is_dir() {
                pending.push(rel.join(&file));
            } else if !rel.as_os_str().is_empty() && path.is_file() {
                for (ext, flag) in EXTENSIONS.iter().zip(EXTENSION_FLAGS) {
                    if let Some(stem) = file.strip_suffix(&format!(".{ext}")) {
                        *found.entry(stem.to_string()).or_default() |= flag;
                    }
                }
            }
        }
        if !found.is_empty() {
            let d = dirs.len() as u16;
            dirs.push(rel.to_str().unwrap().to_string());
            for (name, flags) in found {
                icons.entry(name).or_default().push((d, flags));
            }
        }
    }
    let buckets = icons.len().max(1) as u32;
    let mut out: Vec<u8> = vec![0, 1, 0, 0];
    let put = |out: &mut Vec<u8>, at: usize, v: u32| {
        out[at..at + 4].copy_from_slice(&v.to_be_bytes());
    };
    out.extend([0; 8]);
    put(&mut out, 4, 12);
    out.extend(buckets.to_be_bytes());
    out.extend(std::iter::repeat_n(0xff, 4 * buckets as usize));
    for (name, images) in &icons {
        let head = 16 + 4 * (themecache::hash(name.as_bytes()) % buckets) as usize;
        let at = out.len();
        out.extend(&out[head..head + 4].to_vec());
        out.extend([0; 8]);
        put(&mut out, head, at as u32);
        let len = out.len() as u32;
        put(&mut out, at + 4, len);
        out.extend(name.as_bytes());
        out.push(0);
        let len = out.len() as u32;
        put(&mut out, at + 8, len);
        out.extend((images.len() as u32).to_be_bytes());
        for (d, flags) in images {
            out.extend(d.to_be_bytes());
            out.extend(flags.to_be_bytes());
            out.extend([0; 4]);
        }
    }
    let list = out.len();
    put(&mut out, 8, list as u32);
    out.extend((dirs.len() as u32).to_be_bytes());
    out.extend(std::iter::repeat_n(0, 4 * dirs.len()));
    for (i, dir) in dirs.iter().enumerate() {
        let len = out.len() as u32;
        put(&mut out, list + 4 + 4 * i, len);
        out.extend(dir.as_bytes());
        out.push(0);
    }
    fs::write(theme_dir.join(themecache::FILE), out).unwrap();
}

fn set_mtime(path: &Path, t: std::time::SystemTime) {
    fs::File::open(path).unwrap().set_modified(t).unwrap();
}

/// Every directory under `dir`, `dir` included.
fn all_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![dir.to_path_buf()];
    let mut i = 0;
    while i < out.len() {
        for e in fs::read_dir(&out[i]).unwrap().map(Result::unwrap) {
            if e.file_type().unwrap().is_dir() {
                out.push(e.path());
            }
        }
        i += 1;
    }
    out
}

/// A system root with `test` (fresh cache) inheriting `base` (no cache) inheriting `hicolor`
/// (cache stale in two directories), and a user root whose `test` has a cache older than
/// its directory.
fn cached_fixture() -> (PathBuf, PathBuf) {
    let top = scratch();
    let (system, user) = (top.join("system"), top.join("user"));
    let dirs = "16x16/apps,22x22/apps,24x24/apps,32x32/apps,48x48/apps,64x64/apps,scalable/apps,16x16@2/apps";
    let sections = "[16x16/apps]\nSize=16\nType=Fixed\n\n[22x22/apps]\nSize=22\nType=Fixed\n\n[24x24/apps]\nSize=24\n\n[32x32/apps]\nSize=32\nType=Fixed\n\n[48x48/apps]\nSize=48\nType=Fixed\n\n[64x64/apps]\nSize=64\nType=Fixed\n\n[scalable/apps]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n\n[16x16@2/apps]\nSize=16\nScale=2\nType=Fixed\n";
    let themes: [(&Path, &str, &str, &[&str]); 4] = [
        (
            &system,
            "test",
            "base",
            &[
                "16x16/apps/a.png",
                "16x16/apps/b.svg",
                "16x16/apps/both.png",
                "16x16/apps/both.svg",
                "24x24/apps/t.xpm",
                "24x24/apps/t.png",
                "32x32/apps/a.png",
                "48x48/apps/x.svgz",
                "scalable/apps/s.svg",
                "scalable/apps/a.svg",
                "16x16@2/apps/a.png",
                "16x16@2/apps/b.png",
            ],
        ),
        (&user, "test", "", &["16x16/apps/u.png", "32x32/apps/a.svg"]),
        (
            &system,
            "base",
            "hicolor",
            &[
                "16x16/apps/b.png",
                "16x16/apps/base.png",
                "32x32/apps/base.svg",
                "scalable/apps/u.svg",
            ],
        ),
        (
            &system,
            "hicolor",
            "",
            &[
                "16x16/apps/h.png",
                "16x16/apps/gone.png",
                "48x48/apps/h.png",
                "scalable/apps/h.svg",
                "scalable/apps/t.svg",
            ],
        ),
    ];
    for (root, theme, inherits, files) in themes {
        let dir = root.join(theme);
        fs::create_dir_all(&dir).unwrap();
        if root == system {
            let index = format!(
                "[Icon Theme]\nName={theme}\nInherits={inherits}\nDirectories={dirs}\n\n{sections}"
            );
            fs::write(dir.join("index.theme"), index).unwrap();
        }
        for f in files {
            let p = dir.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"").unwrap();
        }
    }
    std::os::unix::fs::symlink("gone.png", system.join("test/16x16/apps/dangling.png")).unwrap();
    fs::write(system.join("bare.png"), b"").unwrap();
    for theme in [
        system.join("test"),
        system.join("hicolor"),
        user.join("test"),
    ] {
        write_cache(&theme);
    }
    let written = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000);
    let before = written - std::time::Duration::from_secs(1000);
    for dir in all_dirs(&top) {
        set_mtime(&dir, before);
    }
    for theme in [
        system.join("test"),
        system.join("hicolor"),
        user.join("test"),
    ] {
        set_mtime(&theme.join(themecache::FILE), written);
    }
    // Changed after the caches were written.
    fs::remove_file(system.join("hicolor/16x16/apps/gone.png")).unwrap();
    fs::write(system.join("hicolor/48x48/apps/late.png"), b"").unwrap();
    fs::create_dir_all(system.join("test/22x22/apps")).unwrap();
    fs::write(system.join("test/22x22/apps/new.png"), b"").unwrap();
    // Backdated like a copy keeping times: only its new parent shows the change.
    set_mtime(&system.join("test/22x22/apps"), before);
    set_mtime(&system.join("test"), before);
    set_mtime(
        &user.join("test"),
        written + std::time::Duration::from_secs(1),
    );
    (system, user)
}

/// A file a lookup can use: `decode` refuses anything but a regular file.
fn regular(p: PathBuf) -> Option<PathBuf> {
    p.is_file().then_some(p)
}

const NAMES: [&str; 17] = [
    "a",
    "b",
    "both",
    "t",
    "s",
    "u",
    "x",
    "base",
    "h",
    "gone",
    "late",
    "new",
    "dangling",
    "bare",
    "index",
    "icon-theme",
    "nothing",
];

#[test]
fn a_theme_cache_picks_the_files_the_listings_pick() {
    let (system, user) = cached_fixture();
    let roots = [user.clone(), system.clone()];
    let cached = IconTheme::load("test", &roots);
    let listed = listing_only(IconTheme::load("test", &roots));
    for name in NAMES {
        for size in [8, 16, 20, 22, 24, 32, 40, 48, 64, 96, 256, 600] {
            for scale in [1, 2] {
                let want = listed.find_with_extra(name, size, scale, &[], regular);
                let got = cached.find_with_extra(name, size, scale, &[], regular);
                assert_eq!(got, want, "{name} at {size}@{scale}");
                if name != "dangling" {
                    assert_eq!(
                        cached.lookup(name, size, scale),
                        listed.lookup(name, size, scale),
                        "{name} at {size}@{scale}"
                    );
                }
            }
        }
    }
    assert_eq!(
        cached.lookup("late", 48, 1),
        Some(system.join("hicolor/48x48/apps/late.png"))
    );
    assert_eq!(
        cached.lookup("new", 22, 1),
        Some(system.join("test/22x22/apps/new.png"))
    );
    assert_eq!(
        cached.lookup("u", 16, 1),
        Some(user.join("test/16x16/apps/u.png"))
    );
    // The listing names a dangling link that never decodes; the cache skips it.
    assert_eq!(
        listed.lookup("dangling", 16, 1),
        Some(system.join("test/16x16/apps/dangling.png"))
    );
    assert_eq!(cached.lookup("dangling", 16, 1), None);
    fs::remove_dir_all(system.parent().unwrap()).unwrap();
}

#[test]
fn an_icon_installed_or_removed_after_a_lookup_shows_once_reloaded() {
    let (system, user) = cached_fixture();
    let mut icons = IconCache::new(IconTheme::load("test", &[user.clone(), system.clone()]));
    let apps = system.join("test/16x16/apps");
    let t = icons.theme();
    assert_eq!(t.lookup("fresh", 16, 1), None);
    assert_eq!(
        t.lookup("t", 16, 1),
        Some(system.join("test/24x24/apps/t.png"))
    );
    assert_eq!(t.lookup("b", 16, 1), Some(apps.join("b.svg")));
    assert!(t.watch_dirs().contains(&apps));
    fs::write(apps.join("fresh.png"), b"").unwrap();
    fs::write(apps.join("t.png"), b"").unwrap();
    fs::remove_file(apps.join("b.svg")).unwrap();
    assert_eq!(t.lookup("fresh", 16, 1), None, "read once until reloaded");
    icons.reload();
    let t = icons.theme();
    assert_eq!(t.lookup("fresh", 16, 1), Some(apps.join("fresh.png")));
    assert_eq!(t.lookup("t", 16, 1), Some(apps.join("t.png")));
    assert_eq!(
        t.lookup("b", 16, 1),
        Some(system.join("test/16x16@2/apps/b.png"))
    );
    fs::remove_file(apps.join("fresh.png")).unwrap();
    assert_eq!(t.reload().lookup("fresh", 16, 1), None);
    fs::remove_dir_all(system.parent().unwrap()).unwrap();
}

#[test]
fn watched_directories_are_the_roots_homes_and_each_size_directory_or_its_parent() {
    let (system, user) = cached_fixture();
    let unmade = user.join("not-made-yet");
    let t = IconTheme::load("test", &[unmade.clone(), user.clone(), system.clone()]);
    let w = t.watch_dirs();
    for dir in [
        unmade,
        user.clone(),
        system.clone(),
        user.join("test"),
        system.join("hicolor"),
        system.join("test/16x16/apps"),
        system.join("test/22x22/apps"),
        system.join("hicolor/48x48/apps"),
    ] {
        assert!(w.contains(&dir), "{dir:?} watched");
    }
    // hicolor has no 22x22: a 22x22/apps made later shows in hicolor itself.
    assert!(!w.contains(&system.join("hicolor/22x22")));
    assert!(!w.contains(&user.join("test/48x48/apps")));
    assert!(!w.contains(&user.join("base")), "a root without the theme");
    assert_eq!(w.len(), w.iter().collect::<HashSet<_>>().len(), "each once");
    fs::remove_dir_all(system.parent().unwrap()).unwrap();
}

#[test]
fn warming_reads_every_directory_and_keeps_the_answers() {
    let (system, user) = cached_fixture();
    let roots = [user.clone(), system.clone()];
    let (cold, warm) = (
        IconTheme::load("test", &roots),
        IconTheme::load("test", &roots),
    );
    warm.warm();
    assert!(warm.listings.iter().all(|l| l.get().is_some()));
    for name in NAMES {
        for (size, scale) in [(16, 1), (22, 1), (48, 1), (16, 2)] {
            assert_eq!(
                warm.lookup(name, size, scale),
                cold.lookup(name, size, scale)
            );
        }
    }
    fs::remove_dir_all(system.parent().unwrap()).unwrap();
}

#[test]
fn only_directories_that_exist_and_changed_since_the_cache_are_listed() {
    let (system, user) = cached_fixture();
    let t = IconTheme::load("test", &[user.clone(), system.clone()]);
    assert!(t.lookup("nothing", 16, 1).is_none());
    let listing = |dir: &Path| {
        let i = t.dirs.iter().position(|d| d.path == dir).unwrap();
        t.listings[i].get().unwrap()
    };
    let names = |dir: &Path| match listing(dir) {
        Listing::Names(n) => {
            let mut n: Vec<_> = n.iter().map(|f| f.to_str().unwrap()).collect();
            n.sort();
            Some(n)
        }
        Listing::Cached(_) => None,
    };
    assert!(names(&system.join("test/16x16/apps")).is_none());
    assert!(names(&system.join("hicolor/scalable/apps")).is_none());
    assert_eq!(
        names(&system.join("test/22x22/apps")),
        Some(vec!["new.png"])
    );
    assert_eq!(
        names(&system.join("hicolor/48x48/apps")),
        Some(vec!["h.png", "late.png"])
    );
    assert_eq!(
        names(&system.join("hicolor/16x16/apps")),
        Some(vec!["h.png"])
    );
    assert_eq!(names(&user.join("test/16x16/apps")), Some(vec!["u.png"]));
    assert!(
        !t.dirs.iter().any(|d| d.path.starts_with(user.join("base"))),
        "a root without the theme adds none of its directories"
    );
    let base = t
        .homes
        .iter()
        .find(|h| h.path == system.join("base"))
        .unwrap();
    let HomeState::Listed(entries) = base.state() else {
        panic!("base has no cache");
    };
    let mut above: Vec<String> = entries
        .lock()
        .unwrap()
        .keys()
        .map(|k| k.to_str().unwrap().to_string())
        .collect();
    above.sort();
    assert_eq!(
        above,
        ["", "16x16", "32x32", "scalable"],
        "only parents that exist"
    );
    fs::remove_dir_all(system.parent().unwrap()).unwrap();
}

#[test]
fn a_name_the_theme_lacks_wears_its_stand_in_and_an_own_icon_wins() {
    let root = fixture(
        "test",
        INDEX,
        &[
            "32x32/apps/dialog-password.png",
            "32x32/apps/battery.png",
            "32x32/apps/gnome-power-manager.png",
        ],
    );
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    let at = |f: &str| Some(root.join("test/32x32/apps").join(f));
    assert_eq!(
        t.lookup("polkit-gnome-authorization", 32, 1),
        at("dialog-password.png")
    );
    assert_eq!(
        t.lookup("preferences-system-power-management", 32, 1),
        at("gnome-power-manager.png"),
        "the first stand-in the theme has"
    );
    assert!(t.lookup("preferences-system-time", 32, 1).is_none());
    let breeze = root.join("breeze/32x32/apps");
    fs::create_dir_all(&breeze).unwrap();
    fs::write(root.join("breeze/index.theme"), INDEX).unwrap();
    fs::write(breeze.join("preferences-system-power-management.png"), b"").unwrap();
    fs::write(breeze.join("preferences-system-time.png"), b"").unwrap();
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("preferences-system-power-management", 32, 1),
        at("gnome-power-manager.png"),
        "the theme's own stand-in beats the name in a fallback theme"
    );
    assert_eq!(
        t.lookup("preferences-system-time", 32, 1),
        Some(breeze.join("preferences-system-time.png")),
        "with no stand-in in the theme, the fallback's name"
    );
    fs::write(
        root.join("test/32x32/apps/polkit-gnome-authorization.png"),
        b"",
    )
    .unwrap();
    let t = t.reload();
    assert_eq!(
        t.lookup("polkit-gnome-authorization", 32, 1),
        at("polkit-gnome-authorization.png")
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn paint_wears_a_paint_programs_palette_before_the_graphics_category() {
    let root = fixture("test", INDEX, &[]);
    let fallback = |theme: &str, files: &[&str]| {
        let dir = root.join(theme).join("32x32/apps");
        fs::create_dir_all(&dir).unwrap();
        fs::write(root.join(theme).join("index.theme"), INDEX).unwrap();
        for f in files {
            fs::write(dir.join(f), b"").unwrap();
        }
    };
    fallback("breeze", &["kolourpaint.png", "applications-graphics.png"]);
    fallback("Adwaita", &["applications-graphics.png"]);
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("reprise-paint", 32, 1),
        Some(root.join("breeze/32x32/apps/kolourpaint.png"))
    );
    fs::remove_dir_all(root.join("breeze")).unwrap();
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.lookup("reprise-paint", 32, 1),
        Some(root.join("Adwaita/32x32/apps/applications-graphics.png"))
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn breeze_installed_beside_adwaita_only_adds_the_names_adwaita_lacks() {
    let root = fixture("test", INDEX, &[]);
    for (theme, files) in [
        ("Adwaita", &["folder.png"][..]),
        ("breeze", &["folder.png", "kate.png"]),
    ] {
        let dir = root.join(theme).join("32x32/apps");
        fs::create_dir_all(&dir).unwrap();
        fs::write(root.join(theme).join("index.theme"), INDEX).unwrap();
        for f in files {
            fs::write(dir.join(f), b"").unwrap();
        }
    }
    let found = |theme: &str, name: &str| {
        IconTheme::load(theme, std::slice::from_ref(&root)).lookup(name, 32, 1)
    };
    let file = |p: &str| Some(root.join(p));
    for configured in ["test", "hicolor"] {
        assert_eq!(
            found(configured, "folder"),
            file("Adwaita/32x32/apps/folder.png")
        );
        assert_eq!(
            found(configured, "kate"),
            file("breeze/32x32/apps/kate.png")
        );
    }
    assert_eq!(
        found("breeze", "folder"),
        file("breeze/32x32/apps/folder.png"),
        "the configured theme still comes first"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_list_tries_every_name_in_the_configured_theme_before_a_fallback() {
    let root = fixture("test", INDEX, &["32x32/apps/mail-forward.png"]);
    for (theme, file) in [("breeze", "mail-send"), ("hicolor", "mail-message-new")] {
        let dir = root.join(theme).join("32x32/apps");
        fs::create_dir_all(&dir).unwrap();
        fs::write(root.join(theme).join("index.theme"), INDEX).unwrap();
        fs::write(dir.join(format!("{file}.png")), b"").unwrap();
    }
    let names = [
        "mail-send",
        "mail-message-new",
        "mail-forward",
        "internet-mail",
    ];
    let t = IconTheme::load("test", std::slice::from_ref(&root));
    assert_eq!(
        t.rank(&names),
        [
            "mail-forward",
            "mail-send",
            "mail-message-new",
            "internet-mail"
        ],
        "the configured theme's mail-forward first, the rest in list order"
    );
    assert_eq!(
        t.lookup("mail-send", 32, 1),
        Some(root.join("breeze/32x32/apps/mail-send.png")),
        "one name still falls back to breeze"
    );
    let t = IconTheme::load("hicolor", std::slice::from_ref(&root));
    assert_eq!(
        t.rank(&names),
        [
            "mail-message-new",
            "mail-send",
            "mail-forward",
            "internet-mail"
        ],
        "a configured hicolor is the configured theme"
    );
    fs::remove_dir_all(&root).unwrap();
}

/// Any theme resolves `name` to `set`'s own drawing at 16, 24, 32 and 48 px, and to the 32 and
/// 48 px drawings doubled at 64 and 96.
fn draws_own_sizes(name: &str, set: &[&'static crate::art::icons::Icon]) {
    let root = fixture("test", INDEX, &[]);
    let mut c = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert!(c.has(name));
    let sides: Vec<u32> = set.iter().map(|i| i.size().0).collect();
    assert_eq!(sides, [16, 24, 32, 48], "{name} ships 16, 24, 32 and 48 px");
    for icon in set {
        let px = icon.size().0 as i32;
        assert_eq!(
            c.get(name, px),
            Some(icon.canvas()),
            "{name} at {px} is its {px} px drawing"
        );
    }
    for (px, icon) in [(64, set[2]), (96, set[3])] {
        let mut doubled = Canvas::new(px as u32, px as u32);
        icon.paint(&mut doubled, 0, 0, 2);
        assert_eq!(
            c.get(name, px),
            Some(doubled),
            "{name} at {px} doubles a drawing"
        );
    }
}

#[test]
fn show_desktop_is_reprises_monitor_in_any_theme() {
    draws_own_sizes(SHOW_DESKTOP_ICON, crate::art::icons::SHOW_DESKTOP);
}

#[test]
fn magnifier_is_reprises_magnifying_glass_in_any_theme() {
    draws_own_sizes(MAGNIFIER_ICON, crate::art::icons::MAGNIFIER);
}

/// A PDF wears Reprise's labelled page unless the theme has an application-pdf of its own that is
/// not the generic document's file.
#[test]
fn a_pdf_is_the_themes_own_else_reprises_labelled_page() {
    use crate::art::icons::{PDF_16, PDF_32};
    let root = fixture("test", INDEX, &[]);
    let dir = root.join("test/16x16/apps");
    fs::create_dir_all(&dir).unwrap();
    write_png(&dir.join("x-office-document.png"), 1, 1, &[0, 0, 255, 255]);
    let cache = || IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let mut c = cache();
    assert!(c.has("application-pdf"));
    assert_eq!(c.get("application-pdf", 16), Some(PDF_16.canvas()));
    assert_eq!(c.get("application-pdf", 32), Some(PDF_32.canvas()));
    std::os::unix::fs::symlink("x-office-document.png", dir.join("application-pdf.png")).unwrap();
    assert_eq!(
        cache().get("application-pdf", 16),
        Some(PDF_16.canvas()),
        "a link to the generic document"
    );
    fs::remove_file(dir.join("application-pdf.png")).unwrap();
    write_png(&dir.join("application-pdf.png"), 1, 1, &[255, 0, 0, 255]);
    let theirs = cache().get("application-pdf", 16).unwrap();
    assert_eq!(theirs.get(0, 0), 0xFFFF_0000, "the theme's own");
}

/// A text file wears Reprise's lined page unless the configured theme has a text-plain (or the
/// legacy gnome-mime-text-plain) of its own: one that is the generic document (through any
/// chain of links, or a copy), or one only a fallback theme carries, does not count.
#[test]
fn text_plain_is_the_themes_own_else_reprises_lined_page() {
    use crate::art::icons::{TEXT_16, TEXT_32};
    use std::os::unix::fs::symlink;
    let root = fixture("test", INDEX, &[]);
    let dir = root.join("test/16x16/apps");
    fs::create_dir_all(&dir).unwrap();
    write_png(&dir.join("document.png"), 1, 1, &[0, 0, 255, 255]);
    symlink("document.png", dir.join("text-x-generic.png")).unwrap();
    let breeze = root.join("breeze/16x16/apps");
    fs::create_dir_all(&breeze).unwrap();
    fs::write(root.join("breeze/index.theme"), INDEX).unwrap();
    write_png(&breeze.join("text-plain.png"), 1, 1, &[0, 255, 0, 255]);
    let cache = |scale| {
        let mut c = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
        c.set_scale(scale);
        c
    };
    let mut one = cache(1);
    assert!(one.has("text-plain"));
    assert_eq!(one.get("text-plain", 16), Some(TEXT_16.canvas()));
    assert_eq!(one.get("text-plain", 32), Some(TEXT_32.canvas()));
    let mut two = cache(2);
    assert_eq!(
        two.get("text-plain", 16),
        Some(TEXT_32.canvas().at_scale(2)),
        "16 px at scale 2 is the 32 px drawing"
    );
    assert_eq!(two.get("text-plain", 32), Some(TEXT_32.canvas_at(2)));

    symlink("document.png", dir.join("text-link.png")).unwrap();
    symlink("text-link.png", dir.join("text-plain.png")).unwrap();
    assert_eq!(
        cache(1).get("text-plain", 16),
        Some(TEXT_16.canvas()),
        "a chain of links to the generic document's file"
    );
    fs::remove_file(dir.join("text-plain.png")).unwrap();

    fs::copy(
        dir.join("document.png"),
        dir.join("gnome-mime-text-plain.png"),
    )
    .unwrap();
    assert_eq!(
        cache(1).get("text-plain", 16),
        Some(TEXT_16.canvas()),
        "a copy of the generic document"
    );
    write_png(
        &dir.join("gnome-mime-text-plain.png"),
        1,
        1,
        &[255, 0, 0, 255],
    );
    let theirs = cache(1).get("text-plain", 16).unwrap();
    assert_eq!(theirs.get(0, 0), 0xFFFF_0000, "the theme's legacy spelling");
    fs::remove_file(dir.join("gnome-mime-text-plain.png")).unwrap();

    write_png(&dir.join("text-plain.png"), 1, 1, &[255, 0, 0, 255]);
    let theirs = cache(1).get("text-plain", 16).unwrap();
    assert_eq!(theirs.get(0, 0), 0xFFFF_0000, "the theme's own text-plain");
    fs::remove_dir_all(&root).unwrap();
}

/// `printer` is the configured chain's own, else Reprise's; `printer-error` is the chain's own
/// unless that is the printer's file, else whichever printer the cache answers, badged.
#[test]
fn a_printer_is_the_chains_own_else_reprises_and_its_error_badges_that_printer() {
    use crate::art::icons::{PRINTER_16, PRINTER_32};
    use crate::art::printbadge::{Badge, over_ink};
    use std::os::unix::fs::symlink;
    const DEVICES_INDEX: &str = "[Icon Theme]\nName=Test\nInherits=hicolor\nDirectories=16x16/devices,16x16/status\n\n[16x16/devices]\nSize=16\nType=Fixed\n\n[16x16/status]\nSize=16\nType=Fixed\n";
    let root = fixture("test", DEVICES_INDEX, &[]);
    let (devices, status) = (
        root.join("test/16x16/devices"),
        root.join("test/16x16/status"),
    );
    fs::create_dir_all(&devices).unwrap();
    fs::create_dir_all(&status).unwrap();
    let breeze = root.join("breeze/16x16/devices");
    fs::create_dir_all(&breeze).unwrap();
    fs::write(
        root.join("breeze/index.theme"),
        DEVICES_INDEX.replace("16x16/status", "x"),
    )
    .unwrap();
    write_png(&breeze.join("printer.png"), 1, 1, &[0, 255, 0, 255]);
    let cache = |scale| {
        let mut c = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
        c.set_scale(scale);
        c
    };
    let badged = |c: Canvas| Some(over_ink(&c, Badge::Error));

    let mut one = cache(1);
    assert!(one.has("printer") && one.has("printer-error"));
    assert_eq!(one.get("printer", 16), Some(PRINTER_16.canvas()));
    assert_eq!(one.get("printer", 32), Some(PRINTER_32.canvas()));
    assert_eq!(
        cache(2).get("printer", 16),
        Some(PRINTER_32.canvas().at_scale(2))
    );
    assert_eq!(one.get("printer-error", 16), badged(PRINTER_16.canvas()));
    assert_eq!(
        cache(2).get("printer-error", 16),
        badged(PRINTER_32.canvas().at_scale(2))
    );

    write_png(
        &devices.join("printer.png"),
        16,
        16,
        &[255, 0, 0, 255].repeat(256),
    );
    let mut red = Canvas::new(16, 16);
    red.pixels.fill(0xFFFF_0000);
    assert_eq!(
        cache(1).get("printer", 16),
        Some(red.clone()),
        "the chain's own printer"
    );
    assert_eq!(
        cache(1).get("printer-error", 16),
        badged(red.clone()),
        "no printer-error: the chain's printer, badged"
    );

    symlink("../devices/printer.png", status.join("printer-error.png")).unwrap();
    assert_eq!(
        cache(1).get("printer-error", 16),
        badged(red),
        "a printer-error that links to the printer in another folder"
    );
    fs::remove_file(status.join("printer-error.png")).unwrap();

    write_png(&status.join("printer-error.png"), 1, 1, &[0, 0, 255, 255]);
    assert_eq!(
        cache(1).get("printer-error", 16).unwrap().get(0, 0),
        0xFF00_00FF,
        "the chain's own printer-error"
    );
    fs::remove_dir_all(&root).unwrap();
}

/// Glass's printer is the notification area's picture unless the configured chain has its own
/// `printer`; the fallback themes' printer never stands in.
#[test]
fn glass_printer_is_glass_tray_printer_unless_the_chain_has_one() {
    use crate::interface::Interface;
    use crate::trayart::TrayArt;
    let tray =
        |px| crate::interfaces::tray_art(Interface::Glass, TrayArt::Printer { error: false }, px);
    let index = "[Icon Theme]\nName=Test\nInherits=hicolor\nDirectories=16x16/devices\n\n[16x16/devices]\nSize=16\nType=Fixed\n";
    let root = fixture("test", index, &[]);
    let (mine, breeze) = (
        root.join("test/16x16/devices"),
        root.join("breeze/16x16/devices"),
    );
    fs::create_dir_all(&mine).unwrap();
    fs::create_dir_all(&breeze).unwrap();
    fs::write(root.join("breeze/index.theme"), index).unwrap();
    write_png(
        &breeze.join("printer.png"),
        16,
        16,
        &[0, 255, 0, 255].repeat(256),
    );
    let cache = |scale| {
        let mut c = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
        c.set_scale(scale);
        c
    };
    assert!(cache(1).has(GLASS_PRINTER_ICON));
    for px in [16, 32, 48] {
        assert_eq!(
            cache(1).get(GLASS_PRINTER_ICON, px),
            Some(tray(px)),
            "at {px}"
        );
    }
    assert_eq!(
        cache(2).get(GLASS_PRINTER_ICON, 16),
        Some(tray(32).at_scale(2)),
        "scale 2 draws the 32 px picture"
    );

    write_png(
        &mine.join("printer.png"),
        16,
        16,
        &[255, 0, 0, 255].repeat(256),
    );
    assert_eq!(
        cache(1).get(GLASS_PRINTER_ICON, 16).unwrap().get(0, 0),
        0xFFFF_0000,
        "the chain's own printer"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn run_is_reprises_run_picture_in_any_theme() {
    use crate::art::icons::{RUN, filled};
    let root = fixture("test", INDEX, &[]);
    let mut c = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert!(c.has(RUN_ICON));
    for px in [16, 32, 48, 64] {
        assert_eq!(c.get(RUN_ICON, px), Some(filled(RUN, px)), "at {px}");
    }
    fs::remove_dir_all(&root).unwrap();
}

/// The tray inks a glyph printer, which a colour badge would stop: `printer-error` badges
/// Reprise's printer instead, on the tray and off it.
#[test]
fn a_glyph_printer_gives_way_to_reprises_under_the_badge() {
    use crate::art::icons::PRINTER_16;
    use crate::art::printbadge::{Badge, over_ink};
    let index = "[Icon Theme]\nName=Test\nInherits=hicolor\nDirectories=16x16/devices\n\n[16x16/devices]\nSize=16\nType=Fixed\n";
    let root = fixture("test", index, &[]);
    fs::create_dir_all(root.join("test/16x16/devices")).unwrap();
    write_png(
        &root.join("test/16x16/devices/printer.png"),
        16,
        16,
        &[0x40, 0x40, 0x40, 0xff].repeat(256),
    );
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let printer = cache.get_with_extra("printer", 16, &[]).unwrap();
    assert!(
        crate::icon::is_symbolic(&printer),
        "the tray's printer is the glyph"
    );
    let badged = Some(over_ink(&PRINTER_16.canvas(), Badge::Error));
    assert_eq!(
        cache.get_with_extra("printer-error", 16, &[]),
        badged,
        "the tray"
    );
    assert_eq!(cache.get("printer-error", 16), badged, "a plain get");
    fs::remove_dir_all(&root).unwrap();
}

/// A `printer-error` that is any size or spelling of the chain's printer gives way to the badge,
/// even where the printer the lookup answers is another file.
#[test]
fn a_printer_error_linked_to_any_printer_file_badges_the_printer() {
    use crate::art::printbadge::{Badge, over_ink};
    use std::os::unix::fs::symlink;
    let dirs =
        ["16x16", "22x22", "scalable"].map(|d| [format!("{d}/devices"), format!("{d}/status")]);
    let sections: String = (dirs.iter().flatten())
        .map(|d| match d.starts_with("scalable") {
            true => format!("[{d}]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n\n"),
            false => format!("[{d}]\nSize={}\nType=Fixed\n\n", &d[..2]),
        })
        .collect();
    let index = format!(
        "[Icon Theme]\nName=Test\nInherits=hicolor\nDirectories={}\n\n{sections}",
        dirs.iter().flatten().cloned().collect::<Vec<_>>().join(",")
    );
    let root = fixture("test", &index, &[]);
    let at = |d: &str| root.join("test").join(d);
    for d in dirs.iter().flatten() {
        fs::create_dir_all(at(d)).unwrap();
    }
    write_png(
        &at("16x16/devices/printer.png"),
        16,
        16,
        &[255, 0, 0, 255].repeat(256),
    );
    write_png(
        &at("22x22/devices/printer.png"),
        22,
        22,
        &[0, 0, 255, 255].repeat(22 * 22),
    );
    let mut red = Canvas::new(16, 16);
    red.pixels.fill(0xFFFF_0000);
    let error = || {
        let mut c = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
        c.get("printer-error", 16)
    };
    let badged = Some(over_ink(&red, Badge::Error));

    for d in ["16x16", "22x22"] {
        symlink(
            "../devices/printer.png",
            at(d).join("status/printer-error.png"),
        )
        .unwrap();
    }
    assert_eq!(
        error(),
        badged,
        "each size's printer-error links to its printer"
    );
    for d in ["16x16", "22x22"] {
        fs::remove_file(at(d).join("status/printer-error.png")).unwrap();
    }

    fs::write(
        at("scalable/devices/printer.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="lime"/></svg>"#,
    )
    .unwrap();
    symlink(
        "../devices/printer.svg",
        at("scalable/status/printer-error.svg"),
    )
    .unwrap();
    assert_eq!(
        error(),
        badged,
        "a scalable printer-error links to the scalable printer"
    );
    fs::remove_file(at("scalable/status/printer-error.svg")).unwrap();

    write_png(
        &at("16x16/devices/gnome-dev-printer.png"),
        1,
        1,
        &[0, 255, 0, 255],
    );
    symlink(
        "../devices/gnome-dev-printer.png",
        at("16x16/status/printer-error.png"),
    )
    .unwrap();
    assert_eq!(
        error(),
        badged,
        "a printer-error links to the printer's legacy name"
    );
    fs::remove_dir_all(&root).unwrap();
}

/// Between and beyond its drawings the page stays sharp: the drawing and whole multiple that
/// fill the most of the slot, centred.
#[test]
fn the_lined_page_keeps_whole_pixels_at_every_size() {
    use crate::art::icons::{Icon, TEXT_16, TEXT_32, TEXT_48};
    let mut cache = IconCache::new(IconTheme::load("none", &[]));
    let centred = |dpx: u32, icon: &'static Icon, cells: i32| {
        let mut c = Canvas::new(dpx, dpx);
        let at = (dpx as i32 - icon.size().0 as i32 * cells) / 2;
        icon.paint(&mut c, at, at, cells);
        Some(c)
    };
    assert_eq!(cache.get("text-plain", 48), Some(TEXT_48.canvas()));
    assert_eq!(cache.get("text-plain", 24), centred(24, &TEXT_16, 1));
    assert_eq!(cache.get("text-plain", 40), centred(40, &TEXT_32, 1));
    assert_eq!(cache.get("text-plain", 64), centred(64, &TEXT_32, 2));
    assert_eq!(
        cache.get("text-plain", 72),
        centred(72, &TEXT_32, 2),
        "not the 48 alone"
    );
    assert_eq!(
        cache.get("text-plain", 80),
        centred(80, &TEXT_32, 2),
        "not 16 at 5x"
    );
    assert_eq!(cache.get("text-plain", 96), centred(96, &TEXT_48, 2));
}

#[test]
fn a_thumbnail_tile_takes_the_256_px_page_shrunk_at_scale_1_and_2() {
    use crate::art::icons::TEXT_256;
    use crate::controls::shellview::THUMB_INNER;
    let mut cache = IconCache::new(IconTheme::load("none", &[]));
    for dpx in [THUMB_INNER, THUMB_INNER * 2] {
        assert_eq!(
            cache.get("text-plain", dpx as i32),
            Some(TEXT_256.canvas().resample_box(dpx, dpx)),
            "the 256 px page shrunk to {dpx}"
        );
    }
}

/// Back, Forward, Up and the program icon keep the theme's PNG where it is as big as the slot's
/// device px, else take Reprise's drawing at that size.
#[test]
fn a_go_arrow_or_program_icon_smaller_than_its_slot_is_reprises_drawing() {
    use crate::art::goarrow::{self, Arrow};
    use crate::art::programicon;
    let root = fixture("test", INDEX, &[]);
    let (small, big) = (root.join("test/16x16/apps"), root.join("test/32x32/apps"));
    fs::create_dir_all(&small).unwrap();
    fs::create_dir_all(&big).unwrap();
    let ink = |rgba: [u8; 4], n: usize| rgba.repeat(n * n);
    write_png(
        &small.join("go-previous.png"),
        16,
        16,
        &ink([255, 0, 0, 255], 16),
    );
    write_png(&big.join("go-up.png"), 32, 32, &ink([0, 0, 255, 255], 32));
    write_png(
        &small.join("gnome-mime-application-x-executable.png"),
        16,
        16,
        &ink([0, 255, 0, 255], 16),
    );
    let cache = |scale| {
        let mut c = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
        c.set_scale(scale);
        c
    };
    let all = |c: Option<Canvas>, px: u32| c.is_some_and(|c| c.pixels.iter().all(|&p| p == px));
    let mut one = cache(1);
    assert!(
        all(one.get("go-previous", 16), 0xFFFF_0000),
        "the theme's 16 px Back at 16"
    );
    assert_eq!(
        one.get("go-previous", 24),
        Some(goarrow::draw(Arrow::Back, 24)),
        "the drawn Back at 24, over the theme's 16 px one"
    );
    assert!(
        all(one.get("go-up", 24), 0xFF00_00FF),
        "the theme's 32 px Up shrunk to 24"
    );
    assert!(!one.has("go-next"));
    assert_eq!(
        one.get("go-next", 48),
        None,
        "no Forward where no theme has one"
    );
    assert!(
        one.has("application-x-executable"),
        "through its legacy spelling"
    );
    assert!(
        all(one.get("application-x-executable", 16), 0xFF00_FF00),
        "the theme's legacy spelling at 16"
    );
    assert_eq!(
        one.get("application-x-executable", 32),
        Some(programicon::draw(32))
    );

    let mut probed = cache(1);
    probed.set_probe_px(32);
    assert!(probed.has("go-previous"));
    assert_eq!(
        probed.get("go-previous", 32),
        Some(goarrow::draw(Arrow::Back, 32)),
        "the drawn Back after a probe at that size"
    );

    let mut two = cache(2);
    assert_eq!(
        two.get("go-previous", 16),
        Some(goarrow::draw(Arrow::Back, 32).at_scale(2)),
        "16 px at scale 2 is the 32 px drawing"
    );
    let up = two.get("go-up", 16);
    assert_eq!(up.as_ref().map(Canvas::scale), Some(2));
    assert!(
        all(up, 0xFF00_00FF),
        "the theme's 32 px Up at 16 px, scale 2"
    );
    assert_eq!(
        two.get("application-x-executable", 32),
        Some(programicon::draw(64).at_scale(2)),
        "a desktop icon at scale 2 is the 64 px drawing"
    );
    fs::remove_dir_all(&root).unwrap();
}

/// A theme PNG over three quarters of the slot's device px keeps its place; at or under it the
/// drawing stands in, which a deferring loop past 64 device px leaves to a job.
#[test]
fn a_go_arrow_png_over_three_quarters_of_the_slot_keeps_its_place() {
    use crate::art::goarrow::{self, Arrow};
    let root = fixture("test", INDEX, &[]);
    let small = root.join("test/16x16/apps");
    fs::create_dir_all(&small).unwrap();
    write_png(
        &small.join("go-previous.png"),
        22,
        22,
        &[255, 0, 0, 255].repeat(22 * 22),
    );
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let theirs = |c: Option<Canvas>| c.is_some_and(|c| c.pixels.iter().all(|&p| p == 0xFFFF_0000));
    assert!(
        theirs(cache.get("go-previous", 24)),
        "22 px in a 24 px slot"
    );
    assert!(
        theirs(cache.get("go-previous", 29)),
        "22 px in a 29 px slot"
    );
    assert_eq!(
        cache.get("go-previous", 30),
        Some(goarrow::draw(Arrow::Back, 30)),
        "22 px is under three quarters of a 30 px slot"
    );
    let drawn = |px| Some(std::sync::Arc::new(goarrow::draw(Arrow::Back, px)));
    assert_eq!(cache.get_unread("go-previous", 48), Some(drawn(48)));
    assert_eq!(
        cache.get_unread("go-previous", 96),
        None,
        "drawn off the loop"
    );
    assert_eq!(cache.take_wanted(), vec![("go-previous".to_string(), 96)]);
    assert_eq!(
        load_icon(&cache.theme(), "go-previous", 96, 1),
        Some(goarrow::draw(Arrow::Back, 96))
    );
    fs::remove_dir_all(&root).unwrap();
}

/// A FIFO or a link to a device where a go-arrow PNG should be is never opened: the lookup moves
/// on to the next file.
#[test]
fn a_go_arrow_lookup_passes_a_fifo_or_a_device() {
    use crate::art::goarrow::{self, Arrow};
    let root = fixture("test", INDEX, &[]);
    let (small, big) = (root.join("test/16x16/apps"), root.join("test/32x32/apps"));
    fs::create_dir_all(&small).unwrap();
    fs::create_dir_all(&big).unwrap();
    let fifo = std::ffi::CString::new(big.join("go-next.png").to_str().unwrap()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    std::os::unix::fs::symlink("/dev/zero", big.join("go-up.png")).unwrap();
    for name in ["go-next", "go-up"] {
        let path = small.join(format!("{name}.png"));
        write_png(&path, 16, 16, &[255, 0, 0, 255].repeat(16 * 16));
    }
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert_eq!(
        cache.get("go-next", 32),
        Some(goarrow::draw(Arrow::Forward, 32)),
        "past the FIFO to the 16 px PNG, too small for 32"
    );
    assert_eq!(
        cache.get("go-up", 32),
        Some(goarrow::draw(Arrow::Up, 32)),
        "past the link to /dev/zero"
    );
    fs::remove_dir_all(&root).unwrap();
}

/// A `side` px square of one colour at `path`, its folders made.
fn solid_png(path: &Path, side: u32, rgb: [u8; 3]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let px = [rgb[0], rgb[1], rgb[2], 255];
    write_png(path, side, side, &px.repeat((side * side) as usize));
}

const GLYPH: [u8; 3] = [0x23, 0x26, 0x29];
const BLUE: [u8; 3] = [0x3d, 0xae, 0xe9];

fn is_blue(c: &Canvas) -> bool {
    !crate::icon::is_symbolic(c) && c.pixels.iter().any(|&p| p & 0xFF > (p >> 16) & 0xFF)
}

/// A theme that draws a name's 16 px size as a grey glyph and its 32 px size in colour gives
/// the colour drawing at 16 px too, at scale 1 and scale 2 alike.
#[test]
fn a_small_glyph_gives_way_to_the_same_themes_colour_drawing_at_every_scale() {
    let root = fixture("test", INDEX, &[]);
    solid_png(&root.join("test/16x16/apps/folder.png"), 16, GLYPH);
    solid_png(&root.join("test/32x32/apps/folder.png"), 32, BLUE);
    let theme = IconTheme::load("test", std::slice::from_ref(&root));
    for scale in [1, 2] {
        let icon = load_icon(&theme, "folder", 16, scale).unwrap();
        assert!(is_blue(&icon), "scale {scale}: the colour folder");
    }
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    assert!(cache.has("folder"));
    assert!(is_blue(&cache.get("folder", 16).unwrap()), "after a probe");
    fs::remove_dir_all(&root).unwrap();
}

/// A glyph stays when its theme has no colour drawing of the name, even where a later theme
/// in the chain has one; a `-symbolic` name keeps its glyph.
#[test]
fn a_glyph_stays_without_a_colour_drawing_in_its_theme_and_for_a_symbolic_name() {
    let root = fixture("test", INDEX, &[]);
    let hicolor =
        "[Icon Theme]\nName=Hicolor\nDirectories=32x32/apps\n\n[32x32/apps]\nSize=32\nType=Fixed\n";
    fs::create_dir_all(root.join("hicolor")).unwrap();
    fs::write(root.join("hicolor/index.theme"), hicolor).unwrap();
    solid_png(&root.join("test/16x16/apps/only.png"), 16, GLYPH);
    solid_png(&root.join("hicolor/32x32/apps/only.png"), 32, BLUE);
    solid_png(&root.join("test/16x16/apps/go-symbolic.png"), 16, GLYPH);
    solid_png(&root.join("test/32x32/apps/go-symbolic.png"), 32, BLUE);
    let theme = IconTheme::load("test", std::slice::from_ref(&root));
    for name in ["only", "go-symbolic"] {
        let icon = load_icon(&theme, name, 16, 1).unwrap();
        assert!(crate::icon::is_symbolic(&icon), "{name}: the glyph");
    }
    fs::remove_dir_all(&root).unwrap();
}

/// A tray lookup keeps a theme's or an extra folder's glyph for the bar to ink, while a plain
/// `get` on the same cache takes the colour drawing.
#[test]
fn a_tray_lookup_keeps_the_glyph_from_the_theme_and_an_extra_folder() {
    let root = fixture("test", INDEX, &[]);
    solid_png(&root.join("test/16x16/apps/input-keyboard.png"), 16, GLYPH);
    solid_png(&root.join("test/32x32/apps/input-keyboard.png"), 32, BLUE);
    let extra = root.join("extra");
    solid_png(&extra.join("hicolor/16x16/apps/tray.png"), 16, GLYPH);
    solid_png(&extra.join("hicolor/32x32/apps/tray.png"), 32, BLUE);
    fs::create_dir_all(&extra).unwrap();
    let mut cache = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let extras = std::slice::from_ref(&extra);
    for name in ["input-keyboard", "tray"] {
        let icon = cache.get_with_extra(name, 16, extras).unwrap();
        assert!(crate::icon::is_symbolic(&icon), "{name}: the glyph");
    }
    let tray = cache.get_with_extra("input-keyboard", 16, &[]).unwrap();
    assert!(crate::icon::is_symbolic(&tray), "without extra folders");
    assert!(
        is_blue(&cache.get("input-keyboard", 16).unwrap()),
        "a plain get"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn preferences_other_is_the_chains_own_or_its_preferences_system_else_reprises() {
    const CATEGORIES_INDEX: &str = "[Icon Theme]\nName=Test\nInherits=hicolor\nDirectories=16x16/categories\n\n[16x16/categories]\nSize=16\nType=Fixed\n";
    let root = fixture("test", CATEGORIES_INDEX, &[]);
    let mine = root.join("test/16x16/categories");
    let breeze = root.join("breeze/16x16/categories");
    fs::create_dir_all(&mine).unwrap();
    fs::create_dir_all(&breeze).unwrap();
    fs::write(root.join("breeze/index.theme"), CATEGORIES_INDEX).unwrap();
    write_png(
        &breeze.join("preferences-other.png"),
        1,
        1,
        &[0, 255, 0, 255],
    );
    let get = |scale| {
        let mut c = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
        c.set_scale(scale);
        c.get("preferences-other", 16)
    };
    let solid = |argb: u32| {
        let mut c = Canvas::new(16, 16);
        c.pixels.fill(argb);
        Some(c)
    };

    assert_eq!(
        get(1),
        Some(crate::art::programicon::draw(16)),
        "breeze's is not taken"
    );
    assert_eq!(
        get(2),
        Some(crate::art::programicon::draw(32).at_scale(2)),
        "drawn afresh at scale 2"
    );
    write_png(
        &mine.join("preferences-system.png"),
        16,
        16,
        &[0, 0, 255, 255].repeat(256),
    );
    assert_eq!(get(1), solid(0xFF00_00FF), "the chain's preferences-system");
    write_png(
        &mine.join("preferences-other.png"),
        16,
        16,
        &[255, 0, 0, 255].repeat(256),
    );
    assert_eq!(get(1), solid(0xFFFF_0000), "the chain's own");
}

/// Roots named `home` count as under home in the tests below.
fn named_home(root: &Path) -> bool {
    root.ends_with("home")
}

/// A system root with `sys` and a home root with `mine`, both in theme `t`.
fn system_and_home() -> (PathBuf, PathBuf) {
    let system = fixture("t", INDEX, &["16x16/apps/sys.png"]);
    let home = scratch().join("home");
    fs::create_dir_all(home.join("t/16x16/apps")).unwrap();
    fs::write(home.join("t/index.theme"), INDEX).unwrap();
    fs::write(home.join("t/16x16/apps/mine.png"), b"").unwrap();
    (system, home)
}

/// A job on `reads` that holds it until the sender is used or dropped.
fn hold(reads: &Worker) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    drop(reads.send(move || gate.recv().is_ok()));
    go
}

#[test]
fn a_home_root_that_answers_in_time_is_read_with_the_rest() {
    let (system, home) = system_and_home();
    let reads = Worker::new("test");
    let roots = [home.clone(), system.clone()];
    let theme = IconTheme::load_at("t", &roots, &reads, Duration::from_secs(30), named_home);
    assert!(theme.lookup("mine", 16, 1).is_some());
    assert!(theme.lookup("sys", 16, 1).is_some());
    assert!(theme.home_read().is_none(), "nothing is left to read");
    fs::remove_dir_all(&system).unwrap();
    fs::remove_dir_all(home.parent().unwrap()).unwrap();
}

/// Blocks until `theme`'s read of home ends; whether it found a theme.
fn home_read_ends(theme: &IconTheme) -> bool {
    let read = theme.home_read().expect("a read went on");
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    read.on_end(tx);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(30)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
        "the read ends"
    );
    read.found()
}

/// A home that does not answer in time is left out, and later loads of the theme while its read
/// hangs wait for nothing and share that read; once it ends, each reload takes the whole theme.
#[test]
fn a_home_root_past_the_wait_is_left_out_until_its_read_lands() {
    let (system, home) = system_and_home();
    let reads = Worker::new("test");
    let roots = [home.clone(), system.clone()];
    let go = hold(&reads);
    let short = Duration::from_millis(50);
    let first = IconTheme::load_at("t", &roots, &reads, short, named_home);
    assert!(
        first.lookup("sys", 16, 1).is_some(),
        "the system root is read"
    );
    assert!(first.lookup("mine", 16, 1).is_none(), "home is left out");
    assert!(
        first.watch_dirs().iter().all(|d| !d.starts_with(&home)),
        "home is not watched"
    );
    let start = std::time::Instant::now();
    let long = Duration::from_secs(30);
    let second = IconTheme::load_at("t", &roots, &reads, long, named_home);
    let third = IconTheme::load_at("t", &roots, &reads, long, named_home);
    assert!(start.elapsed() < long / 2, "a stuck read is not waited on");
    assert!(third.lookup("mine", 16, 1).is_none());
    drop(go);
    for theme in [&first, &second, &third] {
        assert!(home_read_ends(theme), "the read finds the theme");
        let whole = theme.reload();
        assert!(whole.lookup("mine", 16, 1).is_some(), "home's icons land");
        assert!(whole.lookup("sys", 16, 1).is_some());
        assert!(whole.home_read().is_none());
    }
    fs::remove_dir_all(&system).unwrap();
    fs::remove_dir_all(home.parent().unwrap()).unwrap();
}

#[test]
fn stuck_loads_of_other_themes_or_roots_each_keep_their_read() {
    let (system, home) = system_and_home();
    let reads = Worker::new("test");
    let roots = [home.clone(), system.clone()];
    let go = hold(&reads);
    let short = Duration::from_millis(50);
    let first = IconTheme::load_at("t", &roots, &reads, short, named_home);
    let roots_only_home =
        IconTheme::load_at("t", std::slice::from_ref(&home), &reads, short, named_home);
    let other_theme = IconTheme::load_at("u", &roots, &reads, short, named_home);
    drop(go);
    for t in [&first, &roots_only_home, &other_theme] {
        assert!(home_read_ends(t), "each read finds its theme");
    }
    assert!(roots_only_home.reload().lookup("mine", 16, 1).is_some());
    fs::remove_dir_all(&system).unwrap();
    fs::remove_dir_all(home.parent().unwrap()).unwrap();
}

/// The full-colour names Ubuntu 26.04's `adwaita-icon-theme` 50 and `adwaita-icon-theme-legacy`
/// 46.2 ship that the program entries or their stand-ins name. Another name needs checking there
/// before it joins.
const ADWAITA_50: &[&str] = &[
    "accessories-calculator",
    "accessories-character-map",
    "accessories-text-editor",
    "applets-screenshooter",
    "applications-graphics",
    "appointment-soon",
    "battery",
    "dialog-password",
    "drive-harddisk",
    "image-x-generic",
    "media-eject",
    "media-record",
    "multimedia-volume-control",
    "network-wireless",
    "phone",
    "preferences-desktop-font",
    "preferences-system",
    "preferences-system-network",
    "printer",
    "system-file-manager",
    "system-lock-screen",
    "system-run",
    "system-software-install",
    "system-software-update",
    "system-users",
    "utilities-terminal",
    "x-office-calendar",
    "x-office-document",
];

#[test]
fn every_program_entry_icon_draws_with_only_adwaita_50_and_the_shipped_icons() {
    let repo = crate::crate_dir!().join("../..");
    let root = scratch();
    let dirs = "Directories=16x16/apps,24x24/apps,32x32/apps,48x48/apps,scalable/apps\n\n[16x16/apps]\nSize=16\nType=Fixed\n\n[24x24/apps]\nSize=24\nType=Fixed\n\n[32x32/apps]\nSize=32\nType=Fixed\n\n[48x48/apps]\nSize=48\nType=Fixed\n\n[scalable/apps]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n";
    for (theme, inherits) in [("hicolor", ""), ("Adwaita", "Inherits=hicolor\n")] {
        fs::create_dir_all(root.join(theme).join("32x32/apps")).unwrap();
        let index = format!("[Icon Theme]\nName={theme}\n{inherits}{dirs}");
        fs::write(root.join(theme).join("index.theme"), index).unwrap();
    }
    for name in ADWAITA_50 {
        let file = root.join(format!("Adwaita/32x32/apps/{name}.png"));
        write_png(&file, 32, 32, &[0x80; 32 * 32 * 4]);
    }
    let roots = [root.clone(), repo.join("data/icons")];
    let theme = IconTheme::load("hicolor", &roots);
    let mut entries: Vec<_> = fs::read_dir(repo.join("data/apps"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
        .collect();
    entries.sort();
    assert!(entries.len() > 20, "the program entries are read");
    let mut blank = Vec::new();
    for entry in &entries {
        let text = fs::read_to_string(entry).unwrap();
        let name = text.lines().find_map(|l| l.strip_prefix("Icon=")).unwrap();
        for px in [16, 32] {
            if load_icon(&theme, name, px, 1).is_none() {
                let file = entry.file_name().unwrap().display();
                blank.push(format!("{file} ({name}) at {px} px"));
            }
        }
    }
    fs::remove_dir_all(&root).unwrap();
    assert!(blank.is_empty(), "every entry's icon draws: {blank:#?}");
}

#[test]
fn bluetooth_is_a_fallback_themes_picture_before_reprises_badge() {
    use crate::art::icons::BLUETOOTH;
    const INDEX: &str = "[Icon Theme]\nName=Adwaita\nInherits=hicolor\nDirectories=32x32/devices\n\n[32x32/devices]\nSize=32\nType=Fixed\n";
    let root = fixture("hicolor", &INDEX.replace("Adwaita", "hicolor"), &[]);
    let adwaita = root.join("Adwaita");
    fs::create_dir_all(adwaita.join("32x32/devices")).unwrap();
    fs::write(adwaita.join("index.theme"), INDEX).unwrap();
    let cache = || IconCache::new(IconTheme::load("hicolor", std::slice::from_ref(&root)));

    assert!(
        cache().has("bluetooth"),
        "bluetooth counts with no theme carrying it"
    );
    assert_eq!(
        cache().get("bluetooth", 16),
        Some(BLUETOOTH.canvas()),
        "no theme carries bluetooth: Reprise's badge"
    );

    let file = adwaita.join("32x32/devices/bluetooth.png");
    write_png(&file, 32, 32, &[0, 0, 255, 255].repeat(32 * 32));
    assert_eq!(
        cache().get("bluetooth", 32).unwrap().get(0, 0),
        0xFF00_00FF,
        "the fallback theme's bluetooth"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_deferred_cache_reads_its_theme_once_at_the_first_lookup() {
    let root = fixture("test", INDEX, &["16x16/apps/present.png"]);
    let reads = Arc::new(AtomicUsize::new(0));
    let (read, at) = (reads.clone(), root.clone());
    let mut icons = IconCache::deferred(move || {
        read.fetch_add(1, Ordering::Relaxed);
        IconTheme::load("test", &[at])
    });
    icons.set_scale(2);
    assert!(icons.take_wanted().is_empty());
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    assert!(icons.theme().lookup("present", 16, 1).is_some());
    icons.get("present", 16);
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    fs::remove_dir_all(&root).unwrap();
}
