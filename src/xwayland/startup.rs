//! The `_NET_STARTUP_INFO` messages of the freedesktop startup notification protocol. A program
//! started with `DESKTOP_STARTUP_ID` says `remove: ID=<id>` once its first window comes; Wine says
//! it from that window and sets no `_NET_STARTUP_ID` on it, so the message is all that ties the
//! window to its start.

/// The most messages kept half sent, and the longest one read.
const OPEN_MAX: usize = 16;
const MESSAGE_MAX: usize = 4096;

/// Joins the 20-byte pieces each message comes in, by the window they name.
#[derive(Default)]
pub struct Messages {
    open: Vec<(u32, Vec<u8>)>,
}

impl Messages {
    /// Piece `data` of the message from `window`, its first when `begins`: the startup id once a
    /// `remove:` message is whole.
    pub fn take(&mut self, begins: bool, window: u32, data: &[u8; 20]) -> Option<String> {
        if begins {
            self.open.retain(|(w, _)| *w != window);
            if self.open.len() == OPEN_MAX {
                self.open.remove(0);
            }
            self.open.push((window, Vec::new()));
        }
        let i = self.open.iter().position(|(w, _)| *w == window)?;
        let end = data.iter().position(|&b| b == 0);
        let text = &mut self.open[i].1;
        text.extend(&data[..end.unwrap_or(data.len())]);
        if end.is_none() && text.len() < MESSAGE_MAX {
            return None;
        }
        let (_, text) = self.open.swap_remove(i);
        end.and_then(|_| removed(std::str::from_utf8(&text).ok()?))
    }
}

/// The id a `remove:` message names. Double quotes group a value and a backslash takes the next
/// character as it is.
fn removed(message: &str) -> Option<String> {
    let value = message
        .strip_prefix("remove:")?
        .trim_start()
        .strip_prefix("ID=")?;
    let (mut id, mut quoted) = (String::new(), false);
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => id.extend(chars.next()),
            '"' => quoted = !quoted,
            ' ' if !quoted => break,
            c => id.push(c),
        }
    }
    Some(id).filter(|id| !id.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(m: &mut Messages, window: u32, text: &str) -> Option<String> {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let mut said = None;
        for (i, piece) in bytes.chunks(20).enumerate() {
            let mut data = [0xAA; 20];
            data[..piece.len()].copy_from_slice(piece);
            assert_eq!(said, None, "only the last piece ends it");
            said = m.take(i == 0, window, &data);
        }
        said
    }

    #[test]
    fn a_remove_message_names_its_startup_id() {
        let mut m = Messages::default();
        for (text, id) in [
            (
                "remove: ID=\"XgrWRsqUivvq5ZdLcKyKLC74k2SF69Zb\"",
                "XgrWRsqUivvq5ZdLcKyKLC74k2SF69Zb",
            ),
            ("remove: ID=abc", "abc"),
            ("remove: ID=\"a \\\"b\\\\\" SCREEN=0", "a \"b\\"),
            // The text ends with its piece, so a last one holds only the 0.
            ("remove: ID=123456789", "123456789"),
        ] {
            assert_eq!(send(&mut m, 7, text).as_deref(), Some(id), "{text}");
        }
        for text in ["new: ID=abc NAME=x", "remove: ID=\"\"", "remove: abc", ""] {
            assert_eq!(send(&mut m, 7, text), None, "{text}");
        }
        assert!(m.open.is_empty());
    }

    #[test]
    fn pieces_of_two_windows_messages_do_not_mix_and_what_is_kept_is_bounded() {
        let mut m = Messages::default();
        let first = b"remove: ID=aaaaaaaaaa";
        assert_eq!(m.take(false, 1, b"no message began yet"), None);
        assert_eq!(m.take(true, 1, first[..20].try_into().unwrap()), None);
        assert_eq!(
            send(&mut m, 2, "remove: ID=bbbbbbbbbbbbbbb").as_deref(),
            Some("bbbbbbbbbbbbbbb")
        );
        assert_eq!(m.take(false, 1, &[0; 20]).as_deref(), Some("aaaaaaaaa"));
        for w in 0..100 {
            m.take(true, w, &[b'x'; 20]);
        }
        assert_eq!(m.open.len(), OPEN_MAX);
        for _ in 0..MESSAGE_MAX {
            m.take(false, 99, &[b'x'; 20]);
        }
        assert_eq!(m.open.len(), OPEN_MAX - 1, "one that never ends is dropped");
    }
}
