//! The renderer: Document Viewer started again as `reprise-docview --render --file BYTES
//! --cpu SECONDS [--font SLOT INDEX PATH]...`. It maps its fonts, confines itself
//! ([`confine`]), reads the file from stdin and keeps it open, answering each [`Request`] until
//! its stdin ends. A panic while a page draws or its text is read is that page's
//! [`proto::write_failed`]; the document stays open for the next ask.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::hayro_interpret::util::TransformExt;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{self, Pixmap, RenderContext};
use hayro::{RenderCache, RenderSettings};

use crate::fonts::{Face, Mapped};
use crate::proto::{self, Ask, NotOpened, Opened, Request};

pub mod confine;
mod copy;
mod glyphs;

/// What the viewer allows the renderer, fixed on its command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The longest file.
    pub file: u64,
    /// The CPU time the renderer may spend over its life; the viewer kills it sooner when one
    /// ask runs long.
    pub cpu_seconds: u64,
}

/// The renderer's command line after `--render`.
#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub limits: Limits,
    pub faces: Vec<Face>,
}

impl Args {
    pub fn to_args(&self) -> Vec<OsString> {
        let mut a: Vec<OsString> = vec![
            "--render".into(),
            "--file".into(),
            self.limits.file.to_string().into(),
            "--cpu".into(),
            self.limits.cpu_seconds.to_string().into(),
        ];
        a.extend(crate::fonts::to_args(&self.faces));
        a
    }

    /// The arguments after `--render`, None when they are not the renderer's.
    pub fn parse(args: &[OsString]) -> Option<Args> {
        let mut it = args.iter();
        let mut number = |flag: &str| -> Option<u64> {
            (it.next()? == flag).then_some(())?;
            it.next()?.to_str()?.parse().ok()
        };
        let limits = Limits {
            file: number("--file")?,
            cpu_seconds: number("--cpu")?,
        };
        let mut faces = Vec::new();
        while let Some(flag) = it.next() {
            if flag != "--font" {
                return None;
            }
            let slot = it.next()?.to_str()?.parse().ok()?;
            let index = it.next()?.to_str()?.parse().ok()?;
            let path = PathBuf::from(it.next()?);
            faces.push(Face { slot, index, path });
        }
        Some(Args { limits, faces })
    }
}

/// Runs the renderer on the arguments after `--render`; its exit status.
pub fn main(args: &[OsString]) -> i32 {
    let Some(args) = Args::parse(args) else {
        eprintln!(
            "usage: reprise-docview --render --file BYTES --cpu SECONDS [--font SLOT INDEX PATH]..."
        );
        return 2;
    };
    // The OOM killer's first pick, so it takes the renderer rather than the viewer.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    let fonts = Mapped::map(&args.faces);
    match confine::confine(args.limits, fonts.mapped_bytes()) {
        Ok(c) => {
            if !c.seccomp {
                eprintln!("reprise-docview: no seccomp filter for this architecture");
            }
            if c.landlock == 0 {
                eprintln!("reprise-docview: the kernel has no Landlock");
            }
        }
        Err(e) => {
            eprintln!("reprise-docview: confinement: {e}");
            return 1;
        }
    }
    // A page's panic is its failed reply; the message would only repeat it on stderr.
    std::panic::set_hook(Box::new(|_| {}));
    let served = serve(
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
        args.limits,
        fonts,
    );
    match served {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("reprise-docview: {e}");
            1
        }
    }
}

/// How many pages one render cache serves before it is dropped, so its glyphs and images do
/// not pile up over a long document.
const CACHE_PAGES: u32 = 32;

/// Reads the password and the file on `input`, answers on `output` whether it opened, then
/// answers each ask until `input` ends.
pub fn serve(
    input: &mut impl Read,
    output: &mut impl Write,
    limits: Limits,
    fonts: Mapped,
) -> io::Result<()> {
    let (len, password) = match proto::read_hello(input)? {
        Ok(hello) => hello,
        Err(other) => {
            let why = format!("asked in protocol {other}, it speaks {}", proto::PROTOCOL);
            return proto::write_not_opened(output, &NotOpened::Unreadable(why));
        }
    };
    if len > limits.file {
        let why = format!("{len} bytes, past the {} byte limit", limits.file);
        return proto::write_not_opened(output, &NotOpened::Unreadable(why));
    }
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(len as usize).is_err() {
        let why = format!("no memory for {len} bytes");
        return proto::write_not_opened(output, &NotOpened::Unreadable(why));
    }
    input.take(len).read_to_end(&mut bytes)?;
    let read = catch_unwind(AssertUnwindSafe(|| {
        Pdf::new_with_password(bytes, password.as_str())
    }));
    drop(password);
    let pdf = match read {
        Ok(Ok(pdf)) => pdf,
        Ok(Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected))) => {
            return proto::write_not_opened(output, &NotOpened::Encrypted);
        }
        Ok(Err(LoadPdfError::Decryption(_))) => {
            return proto::write_not_opened(output, &NotOpened::Unsupported);
        }
        Ok(Err(LoadPdfError::Invalid)) => {
            let why = "not a PDF this renderer reads, or damaged".to_string();
            return proto::write_not_opened(output, &NotOpened::Unreadable(why));
        }
        Err(_) => {
            let why = "the reader panicked".to_string();
            return proto::write_not_opened(output, &NotOpened::Unreadable(why));
        }
    };
    let opened = catch_unwind(AssertUnwindSafe(|| opened(&pdf)));
    let Ok(doc) = opened.map_err(drop).and_then(|d| match d.pages.is_empty() {
        true => Err(()),
        false => Ok(d),
    }) else {
        let why = "no pages could be read".to_string();
        return proto::write_not_opened(output, &NotOpened::Unreadable(why));
    };
    proto::write_opened(output, &doc)?;
    let fonts = Arc::new(fonts);
    let settings = InterpreterSettings {
        font_resolver: Arc::new(move |q| Some(fonts.resolve(q))),
        ..InterpreterSettings::default()
    };
    let pages = pdf.pages();
    let mut cache = RenderCache::new();
    let mut served = 0;
    while let Some(request) = Request::read(input)? {
        let ask = match request {
            Request::Draw(ask) => ask,
            Request::Text(page) => {
                let i = page as usize;
                let Some(page) = pages.get(i).filter(|_| i < doc.pages.len()) else {
                    proto::write_failed(output, "no such page")?;
                    continue;
                };
                match catch_unwind(AssertUnwindSafe(|| glyphs::glyphs(page, &settings))) {
                    Ok(g) => proto::write_glyphs(output, &g)?,
                    Err(_) => proto::write_failed(output, "the page's text panicked")?,
                }
                continue;
            }
            Request::Copy { from, to, first } => {
                let count = doc.pages.len();
                match catch_unwind(AssertUnwindSafe(|| {
                    copy::copy(&pdf, from..to, count, first)
                })) {
                    Ok(Ok(copied)) => proto::write_copied(output, &copied)?,
                    Ok(Err(why)) => proto::write_failed(output, &why)?,
                    Err(_) => proto::write_failed(output, "copying the pages panicked")?,
                }
                continue;
            }
        };
        let Some(&size) = doc.pages.get(ask.page as usize) else {
            proto::write_failed(output, "no such page")?;
            continue;
        };
        if !ask.fits(size) {
            proto::write_failed(output, "past the picture limits")?;
            continue;
        }
        if served == CACHE_PAGES {
            cache = RenderCache::new();
            served = 0;
        }
        served += 1;
        let page = &pages[ask.page as usize];
        let drawn = catch_unwind(AssertUnwindSafe(|| {
            #[cfg(debug_assertions)]
            trip::spring(&ask, limits);
            draw(page, size, &cache, &settings, &ask)
        }));
        match drawn {
            Ok(pixmap) => proto::write_picture(output, ask.rect[2], ask.rect[3], argb(&pixmap))?,
            Err(_) => {
                cache = RenderCache::new();
                proto::write_failed(output, "the page's drawing panicked")?;
            }
        }
    }
    Ok(())
}

/// Asks the spawned tests send to make a page's drawing panic, or ask for more memory than the
/// renderer's address space holds. Builds without debug assertions draw them as any other.
#[cfg(debug_assertions)]
pub mod trip {
    use crate::proto::Ask;

    /// An ask at this scale panics.
    pub const PANIC: f32 = f32::MIN_POSITIVE;
    /// An ask at this scale allocates twice the address space the renderer's limits allow.
    pub const HOG: f32 = f32::MIN_POSITIVE * 2.0;

    pub(super) fn spring(ask: &Ask, limits: super::Limits) {
        if ask.scale.to_bits() == PANIC.to_bits() {
            panic!("a test page");
        }
        if ask.scale.to_bits() == HOG.to_bits() {
            let all = super::confine::limits(limits, 0, 0, 0).address_space;
            let past = usize::try_from(all.saturating_mul(2)).unwrap_or(usize::MAX);
            std::hint::black_box(Vec::<u8>::with_capacity(past));
        }
    }
}

/// The pages' sizes, as they show, and the outline.
fn opened(pdf: &Pdf) -> Opened {
    let clamp = |v: f32| match v.is_finite() {
        true => v.clamp(1.0, proto::MAX_POINTS),
        false => 1.0,
    };
    let pages = (pdf.pages().iter().take(proto::MAX_PAGES as usize))
        .map(|p| {
            let (w, h) = p.render_dimensions();
            (clamp(w), clamp(h))
        })
        .collect();
    Opened {
        pages,
        outline: crate::outline::outline(pdf),
    }
}

/// The part of `page`, upright `size` points, `ask` names on white.
fn draw<'a>(
    page: &'a hayro::hayro_interpret::hayro_syntax::page::Page<'a>,
    size: (f32, f32),
    cache: &RenderCache<'a>,
    settings: &InterpreterSettings,
    ask: &Ask,
) -> Pixmap {
    let [x, y, w, h] = ask.rect;
    let (w16, h16) = (w as u16, h as u16);
    let mut ctx = RenderContext::new(w16, h16);
    let s = f64::from(ask.scale);
    let transform = Affine::translate((-f64::from(x), -f64::from(y)))
        * Affine::scale(s)
        * Affine::new(ask.turn.affine(size))
        * page.initial_transform(true).to_kurbo();
    let render = RenderSettings::default();
    hayro::render_into(page, cache, settings, &render, &mut ctx, transform);
    ctx.flush();
    let mut pixmap = Pixmap::new(w16, h16);
    ctx.render_with(
        &mut pixmap,
        &mut vello_cpu::Resources::default(),
        vello_cpu::RasterizerSettings {
            target_init: vello_cpu::TargetInit::Clear(WHITE),
            ..Default::default()
        },
    );
    pixmap
}

/// `pixmap`'s pixels as premultiplied ARGB words.
fn argb(pixmap: &Pixmap) -> impl Iterator<Item = u32> + '_ {
    (pixmap.data().iter())
        .map(|p| u32::from(p.a) << 24 | u32::from(p.r) << 16 | u32::from(p.g) << 8 | u32::from(p.b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use crate::proto::Password;
    use crate::turn::Turn;
    use repriseapp::print::pdf::{Content, Copied, Page, Writer};

    const LIMITS: Limits = Limits {
        file: 1 << 20,
        cpu_seconds: 60,
    };

    /// The replies to opening `file` and to `asks`, in one run of [`serve`].
    fn run(file: &[u8], asks: &[Ask]) -> Vec<u8> {
        let mut input = proto::hello(file.len() as u64, &Password::default()).to_vec();
        input.extend_from_slice(file);
        for a in asks {
            input.extend(a.to_bytes());
        }
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out, LIMITS, Mapped::default()).unwrap();
        out
    }

    #[test]
    fn a_text_ask_gets_the_page_glyphs_and_one_past_the_last_page_fails() {
        let file = fixture::pages(&[(200, 100), (100, 300)]);
        let mut input = proto::hello(file.len() as u64, &Password::default()).to_vec();
        input.extend_from_slice(&file);
        input.extend(Request::Text(1).to_bytes());
        input.extend(Request::Text(2).to_bytes());
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out, LIMITS, Mapped::default()).unwrap();
        let mut r = out.as_slice();
        proto::read_opened(&mut r).unwrap().unwrap();
        let glyphs = proto::read_glyphs(&mut r, (100.0, 300.0)).unwrap().unwrap();
        let text: String = glyphs.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "Page 2");
        assert!(proto::read_glyphs(&mut r, (1.0, 1.0)).unwrap().is_err());
        assert!(r.is_empty());
    }

    /// The text of a print job holding the first page of `copied`, copied with its objects from
    /// 3, at its own size `w` x `h`.
    fn job_text(copied: Copied, (w, h): (f64, f64)) -> String {
        let mut job = Writer::new();
        let forms = job.copy(|first| (first == 3).then_some(copied));
        let form = forms[0].expect("the copied page's form");
        let page = Page {
            size: (w + 20.0, h + 20.0),
            content: Content::Form {
                form,
                at: [10.0, 10.0, w, h],
                turns: 0,
            },
        };
        assert!(job.page(&page));
        let job = Pdf::new(job.finish().unwrap()).expect("the job reads without a password");
        let glyphs = glyphs::glyphs(&job.pages()[0], &InterpreterSettings::default());
        glyphs.iter().map(|g| g.text.as_str()).collect()
    }

    #[test]
    fn a_copy_ask_copies_its_pages_into_a_job_that_reads_their_text() {
        let file = fixture::annotated(&[(200, 100), (100, 300), (50, 50)], 2);
        let mut input = proto::hello(file.len() as u64, &Password::default()).to_vec();
        input.extend_from_slice(&file);
        let copy = Request::Copy {
            from: 1,
            to: 4,
            first: 3,
        };
        input.extend(copy.to_bytes());
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out, LIMITS, Mapped::default()).unwrap();
        let mut r = out.as_slice();
        proto::read_opened(&mut r).unwrap().unwrap();
        let copied = proto::read_copied(&mut r, 3).unwrap().unwrap();
        assert!(r.is_empty());
        let forms: Vec<_> = copied.forms.iter().map(|f| f.map(|f| f.size)).collect();
        assert_eq!(
            forms,
            [Some((100.0, 300.0)), None, None],
            "the annotated page and the one past the last are left to draw"
        );

        assert_eq!(
            job_text(copied, (100.0, 300.0)),
            "Page 2",
            "the job's page holds the text, not a picture of it"
        );
    }

    #[test]
    fn the_arguments_read_back_as_written() {
        let args = Args {
            limits: LIMITS,
            faces: vec![Face {
                slot: 3,
                index: 1,
                path: "/a b/c.ttc".into(),
            }],
        };
        let written = args.to_args();
        assert_eq!(written[0], "--render");
        assert_eq!(Args::parse(&written[1..]), Some(args));
        assert_eq!(Args::parse(&written[1..4]), None);
    }

    #[test]
    fn a_document_opens_and_its_pages_draw_at_the_size_asked() {
        let file = fixture::pages(&[(200, 100), (100, 300)]);
        let whole = Ask {
            page: 0,
            scale: 1.0,
            rect: [0, 0, 200, 100],
            turn: Turn::UP,
        };
        let corner = Ask {
            page: 1,
            scale: 2.0,
            rect: [0, 500, 60, 100],
            turn: Turn::UP,
        };
        let out = run(&file, &[whole, corner]);
        let mut r = out.as_slice();
        let doc = proto::read_opened(&mut r).unwrap().unwrap();
        assert_eq!(doc.pages, vec![(200.0, 100.0), (100.0, 300.0)]);
        let px = proto::read_picture(&mut r, &whole).unwrap().unwrap();
        // The page's blue box spans x 20..120 and y 20..70 up from the bottom edge.
        assert_eq!(px[(100 - 30) * 200 + 50], 0xFF00_00FF, "inside the box");
        assert_eq!(px[10 * 200 + 150], 0xFFFF_FFFF, "the page's white");
        let px = proto::read_picture(&mut r, &corner).unwrap().unwrap();
        assert_eq!(px.len(), 60 * 100);
        // At scale 2 the box's left edge is x 40 and its bottom y 600 - 40.
        assert_eq!(px[50 * 60 + 50], 0xFF00_00FF, "the box, offset by the rect");
        assert_eq!(px[50 * 60 + 30], 0xFFFF_FFFF, "left of the box");
        assert!(r.is_empty());
    }

    #[test]
    fn a_turned_ask_draws_the_page_turned_inside_its_turned_size() {
        let file = fixture::pages(&[(200, 100)]);
        let right = Ask {
            page: 0,
            scale: 1.0,
            rect: [0, 0, 100, 200],
            turn: Turn::UP.right(),
        };
        let wide = Ask {
            rect: [0, 0, 200, 100],
            ..right
        };
        let out = run(&file, &[right, wide]);
        let mut r = out.as_slice();
        proto::read_opened(&mut r).unwrap().unwrap();
        let px = proto::read_picture(&mut r, &right).unwrap().unwrap();
        // The box's upright x 20..120 runs down the turned page; its y 30..80 from the top
        // runs right to left, x 20..70.
        assert_eq!(px[70 * 100 + 45], 0xFF00_00FF, "inside the box");
        assert_eq!(px[150 * 100 + 45], 0xFFFF_FFFF, "below it");
        assert_eq!(px[70 * 100 + 85], 0xFFFF_FFFF, "right of it");
        assert!(
            proto::read_picture(&mut r, &wide).unwrap().is_err(),
            "wider than the turned page"
        );
    }

    #[test]
    fn an_ask_outside_the_page_or_the_caps_fails_and_the_next_still_draws() {
        let file = fixture::pages(&[(200, 100)]);
        let ok = Ask {
            page: 0,
            scale: 0.5,
            rect: [0, 0, 100, 50],
            turn: Turn::UP,
        };
        let asks = [
            Ask { page: 1, ..ok },
            Ask {
                rect: [0, 0, 101, 50],
                ..ok
            },
            Ask {
                scale: f32::INFINITY,
                ..ok
            },
            ok,
        ];
        let out = run(&file, &asks);
        let mut r = out.as_slice();
        proto::read_opened(&mut r).unwrap().unwrap();
        for a in &asks[..3] {
            assert!(
                proto::read_picture(&mut r, a).unwrap().is_err(),
                "{a:?} fails"
            );
        }
        assert!(proto::read_picture(&mut r, &ok).unwrap().is_ok());
    }

    #[test]
    fn an_encrypted_a_malformed_and_an_oversized_file_each_say_why() {
        let opened = |file: &[u8]| proto::read_opened(&mut run(file, &[]).as_slice()).unwrap();
        assert_eq!(opened(&fixture::encrypted()), Err(NotOpened::Encrypted));
        assert!(matches!(
            opened(b"%PDF-1.7\nnot really"),
            Err(NotOpened::Unreadable(_))
        ));
        let input = proto::hello(LIMITS.file + 1, &Password::default()).to_vec();
        let mut out = Vec::new();
        serve(&mut input.as_slice(), &mut out, LIMITS, Mapped::default()).unwrap();
        assert!(matches!(
            proto::read_opened(&mut out.as_slice()).unwrap(),
            Err(NotOpened::Unreadable(why)) if why.contains("past the")
        ));
    }

    #[test]
    fn the_outline_comes_with_the_opened_reply() {
        let out = run(&fixture::with_outline(), &[]);
        let doc = proto::read_opened(&mut out.as_slice()).unwrap().unwrap();
        assert_eq!(doc.pages.len(), 3);
        assert_eq!(doc.outline.len(), 7);
        assert_eq!(doc.outline[2].title, "Section by name");
    }

    #[test]
    fn a_protected_file_opens_with_its_password_alone_and_copies_decrypted() {
        let file = fixture::protected();
        let replies = |password: &str, request: &[u8]| {
            let password = Password::new(zeroize::Zeroizing::new(password.into()));
            let mut input = proto::hello(file.len() as u64, &password).to_vec();
            input.extend_from_slice(&file);
            input.extend_from_slice(request);
            let mut out = Vec::new();
            serve(&mut input.as_slice(), &mut out, LIMITS, Mapped::default()).unwrap();
            out
        };
        for wrong in ["", "olive", "Olive-42"] {
            let opened = proto::read_opened(&mut replies(wrong, &[]).as_slice()).unwrap();
            assert_eq!(opened, Err(NotOpened::Encrypted), "{wrong:?}");
        }
        let out = replies(fixture::PASSWORD, &Request::Text(0).to_bytes());
        let mut r = out.as_slice();
        let doc = proto::read_opened(&mut r).unwrap().unwrap();
        assert_eq!(doc.pages, [(612.0, 792.0)]);
        let glyphs = proto::read_glyphs(&mut r, doc.pages[0]).unwrap().unwrap();
        let text: String = glyphs.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "Page 1");

        let copy = Request::Copy {
            from: 0,
            to: 1,
            first: 3,
        };
        let out = replies(fixture::PASSWORD, &copy.to_bytes());
        let mut r = out.as_slice();
        proto::read_opened(&mut r).unwrap().unwrap();
        let copied = proto::read_copied(&mut r, 1).unwrap().unwrap();
        assert_eq!(job_text(copied, (612.0, 792.0)), "Page 1");
    }
}
