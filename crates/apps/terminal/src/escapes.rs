//! Filters the PTY's output for vte 0.15's parser, whose states it follows: drops overlong OSCs,
//! cuts overlong titles, ends OSC 8 links past their caps and picks out OSC 7.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::links::{self, Osc8};

/// The longest OSC payload passed on, in bytes; a longer one is dropped whole.
pub const OSC_MAX: usize = 64 << 10;
/// The longest OSC 52 passed on: a [`STORE_MAX`](crate::tab::STORE_MAX) store in base64 and its
/// selector. Past [`OSC_MAX`] the rest streams to the parser and no longer decodes.
pub const OSC52_MAX: usize = crate::tab::STORE_MAX.div_ceil(3) * 4 + 64;
/// The longest title OSC passed on, in bytes; a longer title is cut. The library stacks up to 4096
/// titles (CSI 22 t).
const TITLE_OSC_MAX: usize = 4 << 10;

const ESC: u8 = 0x1b;
/// Replaces a dropped escape: ends any string the parser is in, as that would have.
const ST: &[u8] = b"\x1b\\";
/// Replaces a dropped OSC 8: the end of any link.
const LINK_END: &[u8] = b"\x1b]8;;\x1b\\";

#[derive(Default)]
enum State {
    #[default]
    Ground,
    /// After an ESC, which is held.
    Esc,
    /// An OSC, held whole until it ends.
    Osc,
    /// An OSC 52 past [`OSC_MAX`], streamed up to [`OSC52_MAX`]; its payload bytes so far.
    Osc52(usize),
    /// An OSC past its cap, replaced by [`ST`] and dropped up to its end.
    OscDrop,
}

#[derive(Default)]
pub struct Filter {
    state: State,
    /// An escape held until it is known whole: an ESC or an OSC.
    held: Vec<u8>,
    /// The OSC 8 links passed on since the tab's last [`links::sweep`].
    links: Arc<AtomicUsize>,
}

impl Filter {
    /// The count of OSC 8 links passed on, which [`links::sweep`] brings down.
    pub fn opened(&self) -> Arc<AtomicUsize> {
        self.links.clone()
    }

    /// `out` grows by at most `input.len()` and the held bytes. Returns the last OSC 7's URI.
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) -> Option<String> {
        let mut found = None;
        let mut i = 0;
        while i < input.len() {
            match self.state {
                State::Ground => {
                    let run = Self::pass(&input[i..]);
                    out.extend_from_slice(&input[i..i + run]);
                    i += run;
                }
                State::Osc => {
                    let room = (2 + OSC_MAX - self.held.len()).min(input.len() - i);
                    let run = input[i..i + room].iter().position(|&b| b < 0x20).unwrap_or(room);
                    self.held.extend_from_slice(&input[i..i + run]);
                    i += run;
                }
                _ => {}
            }
            if i == input.len() {
                break;
            }
            if let Some(uri) = self.byte(input[i], out) {
                found = Some(uri);
            }
            i += 1;
        }
        found
    }

    /// How much of `input`, from Ground, passes on unchanged: text and the start of each escape but
    /// an OSC. The rest of a CSI holds no ESC, so it passes as text.
    fn pass(input: &[u8]) -> usize {
        let mut i = 0;
        loop {
            i += input[i..].iter().position(|&b| b == ESC).unwrap_or(input.len() - i);
            match input.get(i + 1) {
                Some(&b) if matches!(b, 0x20..=0x7e) && b != b']' => i += 2,
                _ => return i,
            }
        }
    }

    fn byte(&mut self, b: u8, out: &mut Vec<u8>) -> Option<String> {
        match &mut self.state {
            State::Ground => self.escape(out),
            State::Esc => match b {
                ESC => out.push(ESC),
                b']' => {
                    self.held.push(b);
                    self.state = State::Osc;
                }
                // vte runs C0 controls without leaving its escape state, so they may go first.
                _ if runs_inside(b) => out.push(b),
                0x7f..=0xff => {}
                _ => {
                    out.append(&mut self.held);
                    out.push(b);
                    self.state = State::Ground;
                }
            },
            State::Osc => match b {
                0x07 | 0x18 | 0x1a | ESC => {
                    let uri = self.held[2..]
                        .strip_prefix(b"7;")
                        .map(|u| String::from_utf8_lossy(u).into_owned());
                    self.link();
                    self.cut_title();
                    out.append(&mut self.held);
                    self.end_osc(b, out);
                    return uri;
                }
                _ if osc_skips(b) => {}
                _ if self.held.len() - 2 < OSC_MAX => self.held.push(b),
                _ if self.held[2..].starts_with(b"52;") => {
                    out.append(&mut self.held);
                    out.push(b);
                    self.state = State::Osc52(OSC_MAX + 1);
                }
                _ => {
                    let link = self.held[2..].starts_with(b"8;");
                    self.held.clear();
                    out.extend_from_slice(if link { LINK_END } else { ST });
                    self.state = State::OscDrop;
                }
            },
            State::Osc52(n) => match b {
                0x07 | 0x18 | 0x1a | ESC => self.end_osc(b, out),
                _ if osc_skips(b) => {}
                _ if *n < OSC52_MAX => {
                    *n += 1;
                    out.push(b);
                }
                _ if *n == OSC52_MAX => {
                    *n += 1;
                    out.push(0xff);
                }
                _ => {}
            },
            State::OscDrop => match b {
                0x07 => self.state = State::Ground,
                0x18 | 0x1a | ESC => self.end_osc(b, out),
                _ => {}
            },
        }
        None
    }

    /// Counts the held OSC 8 open, or makes it the link's end past a cap.
    fn link(&mut self) {
        let end = match links::osc8(&self.held[2..]) {
            Osc8::Open => {
                let passed = self.links.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < links::LINKS_MAX).then_some(n + 1)
                });
                passed.is_err()
            }
            Osc8::Long => true,
            Osc8::End | Osc8::Other => false,
        };
        if end {
            self.held.truncate(2);
            self.held.extend_from_slice(b"8;;");
        }
    }

    fn cut_title(&mut self) {
        let title = matches!(self.held[2..], [b'0' | b'2', b';', ..]);
        if title && self.held.len() > TITLE_OSC_MAX {
            let mut end = TITLE_OSC_MAX;
            // The library drops a title that is not UTF-8.
            while self.held[end] & 0xc0 == 0x80 {
                end -= 1;
            }
            self.held.truncate(end);
        }
    }

    fn escape(&mut self, out: &mut Vec<u8>) {
        out.append(&mut self.held);
        self.held.push(ESC);
        self.state = State::Esc;
    }

    /// BEL is the terminator, CAN and SUB are also run, ESC starts the next escape.
    fn end_osc(&mut self, b: u8, out: &mut Vec<u8>) {
        match b {
            ESC => self.escape(out),
            _ => {
                out.push(b);
                self.state = State::Ground;
            }
        }
    }
}

/// C0 controls vte runs inside an escape without leaving it.
fn runs_inside(b: u8) -> bool {
    matches!(b, 0x00..=0x17 | 0x19 | 0x1c..=0x1f)
}

fn osc_skips(b: u8) -> bool {
    runs_inside(b) && b != 0x07
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::{Event, EventListener};
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::term::{Config, Term};
    use alacritty_terminal::vte::ansi::Processor;
    use std::sync::{Arc, Mutex};

    fn filtered(chunks: &[&[u8]]) -> Vec<u8> {
        let mut f = Filter::default();
        let mut out = Vec::new();
        for c in chunks {
            f.feed(c, &mut out);
        }
        out
    }

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<Event>>>);
    impl EventListener for Sink {
        fn send_event(&self, ev: Event) {
            self.0.lock().unwrap().push(ev);
        }
    }

    fn parsed(bytes: &[u8]) -> (Term<Sink>, Vec<Event>) {
        let sink = Sink::default();
        let mut term = Term::new(Config::default(), &TermSize::new(80, 24), sink.clone());
        let mut parser: Processor = Processor::new();
        let mut filter = Filter::default();
        for chunk in bytes.chunks(4096) {
            let mut out = Vec::new();
            filter.feed(chunk, &mut out);
            parser.advance(&mut term, &out);
        }
        let events = std::mem::take(&mut *sink.0.lock().unwrap());
        (term, events)
    }

    fn events(bytes: &[u8]) -> Vec<Event> {
        parsed(bytes).1
    }

    fn first_line(bytes: &[u8]) -> String {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line};
        let (term, _) = parsed(bytes);
        let row = &term.grid()[Line(0)];
        let text: String = (0..term.columns()).map(|c| row[Column(c)].c).collect();
        text.trim_end().to_owned()
    }

    fn titles(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Title(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn plain_output_and_short_escapes_pass_unchanged_across_reads() {
        let all: &[u8] = "ls\r\n\x1b[1;31mred\x1b[0m \x1b]0;a title\x07\x1b]8;;http://x\x1b\\link\
             \x1b[22t\x1b[23t é€😀 \x1bP1$qm\x1b\\\x1b_apc\x1b\\\x1b(B\x1b[1\x18\x1b]0;x\x1a\
             \x1b]2;y\x1b[0m\x07"
            .as_bytes();
        let all: &[u8] = &[all, &b"\x9d0;c1\x9c\x7f\xff"[..]].concat();
        for cut in 0..all.len() {
            assert_eq!(filtered(&[&all[..cut], &all[cut..]]), all, "split at {cut}");
        }
    }

    #[test]
    fn an_osc_past_the_cap_is_dropped_whole() {
        let mut long = b"\x1b]0;".to_vec();
        long.resize(4 + OSC_MAX + 1, b'x');
        long.extend_from_slice(b"\x07after");
        assert_eq!(filtered(&[&long]), [ST, b"after"].concat());
        assert!(titles(&events(&long)).is_empty(), "no title is set");
    }

    #[test]
    fn a_link_past_the_osc_cap_ends_the_link_before_it() {
        use alacritty_terminal::index::{Column, Line, Point};
        let mut long = b"\x1b]8;;https://x\x07a\x1b]8;;https://y/".to_vec();
        long.resize(long.len() + OSC_MAX, b'z');
        long.extend_from_slice(b"\x07b");
        let (term, _) = parsed(&long);
        let uri = |c| term.grid()[Point::new(Line(0), Column(c))].hyperlink();
        assert_eq!(uri(0).map(|l| l.uri().to_owned()).as_deref(), Some("https://x"));
        assert_eq!(uri(1), None, "the dropped open ends the link");
    }

    #[test]
    fn an_osc_up_to_the_cap_passes_wherever_a_read_cuts_it() {
        let cap = 2 + OSC_MAX;
        for len in cap - 1..=cap + 1 {
            let mut osc = b"\x1b]7;".to_vec();
            osc.resize(len, b'x');
            osc.extend_from_slice(b"\x07after");
            let passed = if len > cap { [ST, b"after"].concat() } else { osc.clone() };
            for cut in cap - 3..=cap + 3 {
                assert_eq!(filtered(&[&osc[..cut], &osc[cut..]]), passed, "{len} cut at {cut}");
            }
        }
    }

    #[test]
    fn a_title_past_its_cap_is_cut_between_two_characters() {
        let title = format!("x{}", "é".repeat(5000));
        let passed = filtered(&[format!("\x1b]0;{title}").as_bytes(), b"\x07"]);
        assert_eq!(passed.len(), TITLE_OSC_MAX, "a half character and the BEL");
        let shown = titles(&events(&passed)).remove(0);
        assert!(shown.len() > TITLE_OSC_MAX - 8 && title.starts_with(&shown), "{shown}");
    }

    #[test]
    fn a_control_between_esc_and_bracket_still_opens_a_capped_osc() {
        let mut long = b"\x1b\x01]0;".to_vec();
        long.resize(5 + OSC_MAX + 1, b'x');
        long.push(0x07);
        assert_eq!(filtered(&[&long]), [&b"\x01"[..], ST].concat());
    }

    #[test]
    fn an_unended_osc_holds_no_more_than_the_cap() {
        let mut f = Filter::default();
        let mut out = Vec::new();
        f.feed(b"\x1b]0;", &mut out);
        for _ in 0..80 {
            f.feed(&[b'x'; 64 << 10], &mut out);
        }
        assert_eq!(out, ST);
        assert!(f.held.len() <= 2 + OSC_MAX, "held {}", f.held.len());
    }

    #[test]
    fn an_osc_52_past_its_cap_stores_nothing() {
        let mut long = b"\x1b]52;c;".to_vec();
        long.resize(7 + (OSC52_MAX + 1024) / 4 * 4, b'A');
        long.push(0x07);
        let ev = events(&long);
        assert!(!ev.iter().any(|e| matches!(e, Event::ClipboardStore(..))), "the store is dropped");
    }

    #[test]
    fn an_osc_52_past_the_osc_cap_but_within_its_own_stores() {
        let text = "y".repeat(99_999);
        let seq = format!("\x1b]52;c;{}\x07", "eXl5".repeat(33_333));
        let ev = events(seq.as_bytes());
        assert!(
            ev.iter().any(|e| matches!(e, Event::ClipboardStore(_, t) if *t == text)),
            "a 100 KB store arrives whole"
        );
    }

    #[test]
    fn a_capped_osc_ends_where_the_parser_ends_it() {
        for head in [&b"\x1b]0;"[..], b"\x1b]52;c;"] {
            for end in [&b"\x07"[..], b"\x18", b"\x1b\\"] {
                let mut seq = head.to_vec();
                seq.resize(head.len() + OSC52_MAX + 1024, b'A');
                seq.extend_from_slice(end);
                seq.extend_from_slice(b"after");
                let what = format!("{} ended by {}", head.escape_ascii(), end.escape_ascii());
                assert_eq!(first_line(&seq), "after", "{what}");
                assert!(
                    !events(&seq)
                        .iter()
                        .any(|e| matches!(e, Event::Title(..) | Event::ClipboardStore(..))),
                    "{what} sets nothing"
                );
            }
        }
    }

    #[test]
    fn a_dropped_escape_still_ends_the_string_before_it() {
        let mut long = b"\x1b]0;".to_vec();
        long.resize(4 + OSC_MAX + 1, b'x');
        long.push(0x07);
        for before in [&b"\x1bPq"[..], b"\x1b_apc", b"\x1b(", b"\x1b"] {
            let what = before.escape_ascii();
            let osc = [before, &long[..], &b"after"[..]].concat();
            assert_eq!(first_line(&osc), "after", "{what} then a long OSC");
        }
    }

    #[test]
    fn osc7_found_across_chunks_with_either_terminator() {
        let mut f = Filter::default();
        let mut out = Vec::new();
        assert_eq!(f.feed(b"hi \x1b]0;title\x07 \x1b]7;file://h", &mut out), None);
        assert_eq!(
            f.feed(b"/x\x1b", &mut out),
            Some("file://h/x".into()),
            "an ESC ends an OSC, as in vte"
        );
        assert_eq!(f.feed(b"\\ more", &mut out), None);
        assert_eq!(
            f.feed(b"\x1b]7;file:///a\x07\x1b]7;file:///b\x07", &mut out),
            Some("file:///b".into())
        );
        assert_eq!(f.feed(b"\x1b[31m\x1b]70;x\x07", &mut out), None, "OSC 70 is not OSC 7");
    }
}
