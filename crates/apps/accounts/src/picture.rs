//! Account pictures: loaded for the list and the sheet, saved as the PNG AccountsService copies in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use repriseapp::decode::{Budget, Decoders};
use reprisebus::mutex::lock;
use reprisekit::art::userpic::{self, Picture};
use reprisekit::controls::userpicture::PREVIEW_PX;
use reprisekit::interface::Interface;
use reprisekit::ioerr;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::theme::Color;

use crate::acct::User;

const MAX_BYTES: u64 = 16 << 20;
/// The longest side a file is decoded at before it is cut.
const DECODE_MAX: u32 = 1024;
/// The preview at the largest text size offered.
const KEPT_PX: u32 = 2 * PREVIEW_PX;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Stock(Picture),
    /// As [`load_file`] gives it.
    File(Canvas),
}

/// Laid over white, so a transparent picture saves opaque.
pub fn square(c: &Canvas) -> Canvas {
    let side = c.width.min(c.height);
    let r = Rect::new(
        (c.width - side) as i32 / 2,
        (c.height - side) as i32 / 2,
        side as i32,
        side as i32,
    );
    let cut = c.copy_rect(r);
    let mut out = Canvas::new(side, side).filled(Color::rgb(0xff, 0xff, 0xff));
    out.blit_over(0, 0, &cut);
    out
}

/// The square in the middle of the picture, at most [`KEPT_PX`] a side.
pub fn load_file(path: &Path) -> Option<Canvas> {
    let c = square(&decode(path)?);
    let side = c.width.min(KEPT_PX);
    Some(c.resample_box(side, side))
}

fn decode(path: &Path) -> Option<Canvas> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES || meta.len() == 0 {
        return None;
    }
    let d =
        Decoders::default_set().decode_file(path, (DECODE_MAX, DECODE_MAX), Budget::THUMBNAIL)?;
    Some(d.canvas)
}

pub fn draw(src: &Source, px: u32) -> Canvas {
    match src {
        Source::Stock(p) => userpic::draw(*p, px),
        Source::File(c) => c.resample_box(px, px),
    }
}

/// A PNG in the runtime folder for AccountsService to copy. Each save gets a file of its own, which
/// [`crate::acct::apply`] deletes.
pub fn save(src: &Source) -> Result<PathBuf, String> {
    let c = draw(src, userpic::SAVED_PX);
    let dir = reprisexdg::runtime_dir().unwrap_or_else(std::env::temp_dir).join("reprise-accounts");
    std::fs::create_dir_all(&dir).map_err(|e| ioerr::why(&e))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let path = dir.join(format!("picture-{}-{stamp}.png", std::process::id()));
    std::fs::write(&path, reprisekit::raster::to_png(&c)).map_err(|e| ioerr::why(&e))?;
    Ok(path)
}

/// The account's own picture, else the stock one in Blue and the silhouette in Classic and Glass.
pub fn of_user(u: &User, interface: Interface, px: u32) -> Canvas {
    match (&u.face, interface) {
        (Some(c), _) => c.resample_box(px, px),
        (None, Interface::Blue) => userpic::draw(userpic::ALL[u.stock], px),
        (None, Interface::Classic | Interface::Glass) => userpic::silhouette(px),
    }
}

/// [`of_user`], with the stock picture the account's file holds when it holds one.
pub fn own(u: &User, interface: Interface, px: u32) -> (Canvas, Option<Picture>) {
    (of_user(u, interface, px), u.face.as_ref().and_then(userpic::saved_stock))
}

type Kept = HashMap<PathBuf, ((SystemTime, u64), Canvas)>;

/// By path, with the time and size of the file: each read of the accounts asks for every picture.
static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);

fn load_kept(path: &Path) -> Option<Canvas> {
    let meta = std::fs::metadata(path).ok()?;
    let stamp = (meta.modified().ok()?, meta.len());
    if let Some((_, c)) = lock(&KEPT).get(path).filter(|(was, _)| *was == stamp) {
        return Some(c.clone());
    }
    let c = load_file(path)?;
    lock(&KEPT).insert(path.to_path_buf(), (stamp, c.clone()));
    Some(c)
}

/// For [`User::face`]: your `~/.face` first, as the Start panel reads it, then AccountsService's
/// file. Decodes, so not for an event loop.
pub fn file_of(u: &User) -> Option<Canvas> {
    let face =
        u.you.then(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".face"))).flatten();
    face.iter()
        .map(PathBuf::as_path)
        .chain((!u.icon.is_empty()).then(|| Path::new(&u.icon)))
        .find_map(load_kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_without_a_picture_shows_its_blue_stock_picture_in_blue_only() {
        let u = User { stock: 3, ..User::default() };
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
            let c = draw(&Source::Stock(p), userpic::SAVED_PX);
            let png = reprisekit::raster::to_png(&c);
            std::fs::write(dir.join(format!("u{i}")), &png).unwrap();
            files.push(format!("{:016x}", stock::fnv(&png)));
        }
        let known: Vec<_> = (0..stock::COUNT).map(|i| stock::own(&dir, &format!("u{i}"))).collect();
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
    fn a_saved_stock_picture_reads_back_square_and_again_only_once_it_changed() {
        let path = save(&Source::Stock(Picture::Planet)).unwrap();
        assert!(path.starts_with(std::env::var_os("XDG_RUNTIME_DIR").unwrap()));
        let mut u = User { icon: path.to_string_lossy().into_owned(), ..User::default() };
        u.face = file_of(&u);
        let (back, stock) = own(&u, Interface::Glass, 48);
        assert_eq!(stock, Some(Picture::Planet));
        assert_eq!((back.width, back.height), (48, 48));
        assert_eq!(
            back.get(2, 2),
            userpic::draw(Picture::Planet, 48).get(2, 2),
            "the dark sky survives the round trip"
        );
        assert!(load_file(Path::new("/nonexistent/picture.png")).is_none());

        // No picture any more, so only one that is not decoded again still shows.
        let meta = std::fs::metadata(&path).unwrap();
        std::fs::write(&path, vec![0; meta.len() as usize]).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(meta.modified().unwrap()).unwrap();
        assert_eq!(file_of(&u), u.face);
        file.set_modified(meta.modified().unwrap() + std::time::Duration::from_nanos(1)).unwrap();
        assert_eq!(file_of(&u), None);
    }
}
