use super::*;
use crate::place::Place;
use crate::tests::{test_ctx, wake_until};
use reprisefs::apps::MimeDb;
use reprisefs::ops::DropOp;
use std::path::Path;

/// A PNG 40 px wide and 20 tall in one colour.
fn png(rgb: [u8; 3]) -> Vec<u8> {
    let pixels = [rgb[0], rgb[1], rgb[2], 255].repeat(800);
    let picture = reprisefs::thumbnails::Rgba {
        width: 40,
        height: 20,
        pixels: &pixels,
    };
    reprisefs::thumbnails::encode(&picture, &[]).expect("a PNG")
}

/// An Explorer on a folder holding `there`, asked to put `coming` of the same name over it.
fn asked(name: &str, there: &[u8], coming: &[u8], ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for (d, body) in [(&src, coming), (&dest, there)] {
        std::fs::create_dir(d).expect("mkdir");
        std::fs::write(d.join(name), body).expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), ctx);
    ex.globs = Arc::new(MimeDb::parse(["50:image/png:*.png\n50:text/plain:*.txt\n"]));
    ex.globs_landed = true;
    let copy = |_: &Path| Some(DropOp::Copy);
    ex.put_all(&[src.join(name)], &dest, &copy, false, ctx);
    wake_until(&mut ex, ctx, |ex| {
        matches!(ex.dialog(), Some(Dialog::Replace(_)))
    });
    (t, ex)
}

fn fields(ex: &Explorer) -> &replacebox::Fields {
    match ex.dialog() {
        Some(Dialog::Replace(r)) => &r.fields,
        _ => panic!("the replace prompt is up"),
    }
}

fn pictures(ex: &Explorer) -> [Option<u32>; 2] {
    match &fields(ex).subject {
        replacebox::Subject::File { existing, incoming } => [existing, incoming].map(|s| {
            let c = s.picture.as_ref()?;
            assert_eq!((c.width, c.height), (40, 20), "never past its own size");
            Some(c.pixels[c.pixels.len() / 2])
        }),
        replacebox::Subject::Folder(_) => panic!("a file clash"),
    }
}

fn read_out(ex: &Explorer) -> bool {
    matches!(ex.dialog(), Some(Dialog::Replace(r))
        if r.look.as_ref().is_some_and(|l| l.same.is_none()))
}

/// Each file's own picture comes into its row, and the prompt says nothing about pictures that
/// differ.
#[test]
fn the_prompt_shows_each_files_picture() {
    let mut ctx = test_ctx();
    let (red, blue) = (png([255, 0, 0]), png([0, 0, 255]));
    let (_t, mut ex) = asked("a.png", &red, &blue, &mut ctx);
    assert!(fields(&ex).pictures, "room for them from the start");
    wake_until(&mut ex, &mut ctx, |ex| {
        pictures(ex).iter().all(Option::is_some)
    });
    assert_eq!(pictures(&ex), [Some(0xffff0000), Some(0xff0000ff)]);
    wake_until(&mut ex, &mut ctx, read_out);
    assert!(!fields(&ex).same);
}

/// A picture's width and height come into its row off its header; a file whose header states none,
/// and a link, keep their size alone.
#[test]
fn the_prompt_shows_each_pictures_width_and_height() {
    let mut ctx = test_ctx();
    let red = png([255, 0, 0]);
    let measured = |ex: &mut Explorer, ctx: &mut Ctx| {
        wake_until(ex, ctx, |ex| {
            matches!(ex.dialog(), Some(Dialog::Replace(r))
                if r.look.as_ref().is_some_and(|l| l.dims.is_none()))
        });
        let replacebox::Subject::File { existing, incoming } = &fields(ex).subject else {
            panic!("a file clash");
        };
        [existing.dims, incoming.dims]
    };
    let (t, mut ex) = asked("a.png", &red, b"no picture", &mut ctx);
    assert_eq!(measured(&mut ex, &mut ctx), [Some((40, 20)), None]);
    ex.dismiss_up(&mut ctx);
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    std::fs::remove_file(src.join("a.png")).expect("remove");
    std::os::unix::fs::symlink(dest.join("a.png"), src.join("a.png")).expect("a link");
    let copy = |_: &Path| Some(DropOp::Copy);
    ex.put_all(&[src.join("a.png")], &dest, &copy, false, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        matches!(ex.dialog(), Some(Dialog::Replace(_)))
    });
    assert_eq!(
        measured(&mut ex, &mut ctx),
        [Some((40, 20)), None],
        "a link"
    );
}

#[test]
fn the_prompt_says_when_the_files_hold_the_same_bytes() {
    let mut ctx = test_ctx();
    let (_t, mut ex) = asked("a.txt", b"one", b"one", &mut ctx);
    assert!(!fields(&ex).pictures, "a text file has no picture");
    wake_until(&mut ex, &mut ctx, |ex| fields(ex).same);
    let (_t, mut ex) = asked("a.txt", b"one", b"two", &mut ctx);
    wake_until(&mut ex, &mut ctx, read_out);
    assert!(!fields(&ex).same, "the same size only");
}

/// The comparison ends with the prompt it is for.
#[test]
fn an_answer_stops_the_reading() {
    let mut ctx = test_ctx();
    let (_t, mut ex) = asked("a.txt", b"one", b"one", &mut ctx);
    let stop = match ex.dialog() {
        Some(Dialog::Replace(r)) => r.look.as_ref().expect("two files").stop.clone(),
        _ => panic!("the replace prompt is up"),
    };
    assert!(!stop.load(Ordering::Relaxed));
    ex.dismiss_up(&mut ctx);
    assert!(stop.load(Ordering::Relaxed));
}

/// However the prompt closes, a picture still to be made is not.
#[test]
fn an_answer_drops_the_pictures_not_made() {
    let mut ctx = test_ctx();
    let red = png([255, 0, 0]);
    let closes: [fn(&mut Explorer, &mut Ctx); 2] = [
        |ex, ctx| drop(ex.dismiss_up(ctx)),
        |ex, ctx| drop(ex.replace_answered(replacebox::Choice::No, ctx)),
    ];
    for close in closes {
        let (t, mut ex) = asked("a.png", &red, &red, &mut ctx);
        let late = t.path().join("late.png");
        let at = (ex.look_generation, ctx.icons.scale());
        let thumbs = ex.look_thumbs.as_mut().expect("two pictures");
        // Its file is never there, so nothing answers for it while the prompt is up.
        thumbs.request(late.clone(), at.0, at.1);
        close(&mut ex, &mut ctx);
        assert!(ex.dialog().is_none());
        assert!(!ex.look_thumbs.as_ref().expect("kept").asked(&late, at.1));
    }
}
