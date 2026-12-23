//! Account pictures: loading one for the list and the sheet, cutting a
//! picture file to a centred square, and saving the chosen one as the PNG
//! AccountsService copies in.

use std::path::{Path, PathBuf};

use repriseapp::decode::Decoders;
use reprisekit::art::userpic::{self, Picture};
use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::theme::Color;
use reprisekit::tr;

use crate::acct::User;

/// Files bigger than this are not taken as pictures.
const MAX_BYTES: u64 = 16 << 20;
/// The longest side a file is decoded at before it is cut.
const DECODE_MAX: u32 = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Stock(Picture),
    File(PathBuf),
}

/// The centred square of `c`, its shorter side long, laid over white so
/// a transparent picture saves opaque.
pub fn square(c: &Canvas) -> Canvas {
    let side = c.width.min(c.height);
    let r = Rect::new(
        (c.width - side) as i32 / 2,
        (c.height - side) as i32 / 2,
        side as i32,
        side as i32,
    );
    let cut = c.copy_rect(r);
    let mut out = Canvas::new(side, side);
    out.fill_rect(out.bounds(), Color::rgb(0xff, 0xff, 0xff));
    out.blit_over(0, 0, &cut);
    out
}

pub fn load_file(path: &Path, px: u32) -> Option<Canvas> {
    decode(path).map(|c| square(&c).resample_box(px, px))
}

fn decode(path: &Path) -> Option<Canvas> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES || meta.len() == 0 {
        return None;
    }
    let d = Decoders::default_set().decode_file(path, (DECODE_MAX, DECODE_MAX))?;
    Some(d.canvas)
}

pub fn load(src: &Source, px: u32) -> Option<Canvas> {
    match src {
        Source::Stock(p) => Some(userpic::draw(*p, px)),
        Source::File(path) => load_file(path, px),
    }
}

/// `src` saved at [`userpic::SAVED_PX`] as a PNG in the runtime folder,
/// for AccountsService to copy. Each save gets a file of its own, which [`crate::acct::apply`] deletes.
pub fn save(src: &Source) -> Result<PathBuf, String> {
    let c = load(src, userpic::SAVED_PX).ok_or_else(|| tr!("accounts-not-readable-picture"))?;
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("reprise-accounts");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let path = dir.join(format!("picture-{}-{stamp}.png", std::process::id()));
    std::fs::write(&path, reprisekit::raster::to_png(&c)).map_err(|e| e.to_string())?;
    Ok(path)
}

/// The picture a user's list row and sheet show: your `~/.face` first, as
/// the Start panel reads it, then AccountsService's file, else in Blue the
/// account's stock picture (as the Start panel, lock and login screen show it
/// there) and in Classic and Glass the silhouette.
pub fn of_user(u: &User, interface: Interface, px: u32) -> Canvas {
    match file_of(u) {
        Some(c) => square(&c).resample_box(px, px),
        None => fallback(u, interface, px),
    }
}

/// [`of_user`], with the stock picture the account's file holds when it holds one.
pub fn own(u: &User, interface: Interface, px: u32) -> (Canvas, Option<Picture>) {
    match file_of(u) {
        Some(c) => (square(&c).resample_box(px, px), userpic::saved_stock(&c)),
        None => (fallback(u, interface, px), None),
    }
}

fn file_of(u: &User) -> Option<Canvas> {
    let face = u
        .you
        .then(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".face")))
        .flatten();
    face.iter()
        .map(PathBuf::as_path)
        .chain((!u.icon.is_empty()).then(|| Path::new(&u.icon)))
        .find_map(decode)
}

fn fallback(u: &User, interface: Interface, px: u32) -> Canvas {
    match interface {
        Interface::Blue => userpic::draw(userpic::ALL[u.stock], px),
        Interface::Classic | Interface::Glass => userpic::silhouette(px),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_without_a_picture_shows_its_blue_stock_picture_in_blue_only() {
        let u = User {
            stock: 3,
            ..User::default()
        };
        let stock = userpic::draw(userpic::ALL[3], 48);
        assert!(of_user(&u, Interface::Blue, 48) == stock);
        for i in [Interface::Classic, Interface::Glass] {
            assert!(of_user(&u, i, 48) == userpic::silhouette(48), "{i:?}");
        }
    }

    #[test]
    fn a_wide_picture_is_cut_to_its_centre() {
        let mut c = Canvas::new(30, 10);
        c.fill_rect(c.bounds(), Color::rgb(255, 0, 0));
        c.fill_rect(Rect::new(10, 0, 10, 10), Color::rgb(0, 0, 255));
        let s = square(&c);
        assert_eq!((s.width, s.height), (10, 10));
        for (x, y) in [(0, 0), (9, 9), (5, 5)] {
            assert_eq!(s.get(x, y), Color::rgb(0, 0, 255).argb(), "{x},{y}");
        }
    }

    #[test]
    fn a_transparent_picture_squares_onto_white() {
        let c = Canvas::new(4, 6);
        let s = square(&c);
        assert_eq!((s.width, s.height), (4, 4));
        assert_eq!(s.get(1, 1), Color::rgb(255, 255, 255).argb());
    }

    #[test]
    fn root_knows_a_saved_stock_picture_by_its_bytes() {
        use repriselogin::stock::{self, Own};
        assert_eq!(stock::COUNT, userpic::ALL.len());
        let dir = std::env::temp_dir().join(format!("reprise-stock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        for (i, p) in userpic::ALL.into_iter().enumerate() {
            let c = load(&Source::Stock(p), userpic::SAVED_PX).unwrap();
            let png = reprisekit::raster::to_png(&c);
            std::fs::write(dir.join(format!("u{i}")), &png).unwrap();
            files.push(format!("{:016x}", stock::fnv(&png)));
        }
        let known: Vec<_> = (0..stock::COUNT)
            .map(|i| stock::own(&dir, &format!("u{i}")))
            .collect();
        let want: Vec<_> = (0..stock::COUNT).map(Own::Stock).collect();
        let line = files.join(" ");
        assert_eq!(known, want, "add a line to stock-files.txt: {line}");
        std::fs::write(dir.join("photo"), "a photo").unwrap();
        assert_eq!(stock::own(&dir, "photo"), Own::Other);
        assert_eq!(stock::own(&dir, "nobody"), Own::None);
        assert_eq!(stock::own(&dir, "../u0"), Own::None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_saved_stock_picture_reads_back_square() {
        let dir =
            std::env::temp_dir().join(format!("reprise-accounts-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: the test sets the variable before anything reads it, and
        // no other test in this crate reads XDG_RUNTIME_DIR.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", &dir) };
        let path = save(&Source::Stock(Picture::Planet)).unwrap();
        assert!(path.starts_with(&dir));
        let u = User {
            icon: path.to_string_lossy().into_owned(),
            ..User::default()
        };
        assert_eq!(own(&u, Interface::Glass, 48).1, Some(Picture::Planet));
        let back = load_file(&path, 48).unwrap();
        assert_eq!((back.width, back.height), (48, 48));
        assert_eq!(
            back.get(2, 2),
            userpic::draw(Picture::Planet, 48).get(2, 2),
            "the dark sky survives the round trip"
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load_file(Path::new("/nonexistent/picture.png"), 48).is_none());
    }
}
