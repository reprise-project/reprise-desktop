//! What a message box says, and the lists in it a box taller than its screen cuts.

use std::ops::Range;

/// A box's text with the lists in it. A box they make too tall shows fewer items and counts the
/// rest ([`super::Fields::max_h`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub lists: Vec<List>,
}

/// Where in its text a list stands, on lines of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    /// The bytes of each item.
    items: Vec<Range<usize>>,
    /// How many more the line after them counts; no such line at 0.
    more: usize,
    /// Where the list and that line end.
    end: usize,
}

/// The line that counts the items a list leaves out.
fn count_line(more: usize) -> String {
    tr!("msgbox-more", count = more)
}

impl Message {
    /// A list of `items` a line each, with a line that counts the `more` it leaves out.
    pub fn list(items: &[String], more: usize) -> Message {
        Message::list_counted(items, more, &count_line(more))
    }

    /// [`Message::list`] whose last line, for the `more` it leaves out, is `line`.
    pub fn list_counted(items: &[String], more: usize, line: &str) -> Message {
        let (mut text, mut at) = (String::new(), Vec::new());
        for item in items {
            if !at.is_empty() {
                text.push('\n');
            }
            let start = text.len();
            text.push_str(item);
            at.push(start..text.len());
        }
        if more > 0 {
            if !at.is_empty() {
                text.push('\n');
            }
            text.push_str(line);
        }
        let list = List {
            items: at,
            more,
            end: text.len(),
        };
        Message {
            text,
            lists: vec![list],
        }
    }

    /// This message where `around` puts the text it is given, such as a Fluent variable on a line
    /// of its own.
    pub fn within(self, around: impl FnOnce(&str) -> String) -> Message {
        // A mark no file name or translation holds, so the place is found whatever stands around.
        const HERE: &str = "\0";
        let frame = around(HERE);
        match frame.split_once(HERE) {
            Some((before, after)) => {
                let mut m = Message::from(before);
                m = m.and(self);
                m.text.push_str(after);
                m
            }
            None => frame.into(),
        }
    }

    /// This message, a blank line, then `next`.
    pub fn then(mut self, next: impl Into<Message>) -> Message {
        self.text.push_str("\n\n");
        self.and(next.into())
    }

    /// This message with `next` right behind it.
    pub fn and(mut self, next: Message) -> Message {
        let by = self.text.len();
        self.text.push_str(&next.text);
        self.lists.extend(next.lists.into_iter().map(|l| {
            List {
                items: (l.items.into_iter())
                    .map(|r| r.start + by..r.end + by)
                    .collect(),
                end: l.end + by,
                ..l
            }
        }));
        self
    }
}

/// `text` with as few items of its `lists` left out as make it `fit`, each list keeping one;
/// None when it fits whole or holds nothing to leave out.
pub fn cut(text: &str, lists: &[List], fit: impl Fn(&str) -> bool) -> Option<String> {
    let most: usize = lists.iter().map(|l| l.items.len().saturating_sub(1)).sum();
    if most == 0 || fit(text) {
        return None;
    }
    let (mut few, mut many) = (1, most);
    while few < many {
        let mid = (few + many) / 2;
        match fit(&without(text, lists, mid)) {
            true => many = mid,
            false => few = mid + 1,
        }
    }
    Some(without(text, lists, few))
}

/// `text` with `n` items left out, each time the last one of the list that shows the most.
fn without(text: &str, lists: &[List], n: usize) -> String {
    let mut kept: Vec<usize> = lists.iter().map(|l| l.items.len()).collect();
    for _ in 0..n {
        if let Some(k) = kept.iter_mut().max().filter(|k| **k > 1) {
            *k -= 1;
        }
    }
    let mut text = text.to_string();
    for (l, k) in lists.iter().zip(kept).rev() {
        let out = l.items.len() - k;
        if out > 0 {
            let line = format!("\n{}", count_line(l.more + out));
            text.replace_range(l.items[k - 1].end..l.end, &line);
        }
    }
    text
}

impl From<String> for Message {
    fn from(text: String) -> Message {
        Message {
            text,
            lists: Vec::new(),
        }
    }
}

impl From<&str> for Message {
    fn from(text: &str) -> Message {
        text.to_string().into()
    }
}

impl std::ops::Deref for Message {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl PartialEq<str> for Message {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<&str> for Message {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl PartialEq<String> for Message {
    fn eq(&self, other: &String) -> bool {
        self.text == *other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn at_most(lines: usize) -> impl Fn(&str) -> bool {
        move |t| t.split('\n').count() <= lines
    }

    #[test]
    fn a_cut_list_adds_what_it_leaves_out_to_its_count() {
        let m = Message::list(&items(&["a", "b", "c", "d"]), 3)
            .within(|items| format!("Items of a:\n\n{items}\n\nGo on?"));
        assert_eq!(m, "Items of a:\n\na\nb\nc\nd\nand 3 more items\n\nGo on?");
        assert_eq!(cut(&m, &m.lists, at_most(9)), None);
        assert_eq!(
            cut(&m, &m.lists, at_most(7)).as_deref(),
            Some("Items of a:\n\na\nb\nand 5 more items\n\nGo on?")
        );
        assert_eq!(
            cut(&m, &m.lists, |_| false).as_deref(),
            Some("Items of a:\n\na\nand 6 more items\n\nGo on?"),
            "one item stays"
        );
    }

    #[test]
    fn the_longer_of_two_lists_is_cut_first() {
        let m = Message::list(&items(&["a", "b"]), 0)
            .within(|items| format!("One\n{items}"))
            .then(Message::list(&items(&["c", "d", "e", "f"]), 0).within(|i| format!("Two\n{i}")));
        assert_eq!(m, "One\na\nb\n\nTwo\nc\nd\ne\nf");
        assert_eq!(
            cut(&m, &m.lists, at_most(8)).as_deref(),
            Some("One\na\nb\n\nTwo\nc\nd\nand 2 more items")
        );
    }

    #[test]
    fn a_name_with_a_line_break_goes_whole() {
        let m = Message::list(&items(&["a", "b\nb", "c\nc"]), 0);
        assert_eq!(
            cut(&m, &m.lists, at_most(4)).as_deref(),
            Some("a\nb\nb\nand 1 more item")
        );
    }

    #[test]
    fn a_text_with_no_list_is_never_cut() {
        assert_eq!(cut("a\nb", &[], at_most(1)), None);
        let one = Message::list(&items(&["a"]), 0);
        assert_eq!(cut(&one, &one.lists, |_| false), None);
    }
}
