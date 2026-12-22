//! What a message box says, and the lists in it a box taller than its screen cuts.

use std::ops::Range;

/// A box's text with the lists in it. A box they make too tall shows fewer items and counts the
/// rest ([`super::Fields::max_h`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub lists: Vec<List>,
    /// The text to copy: `text` with every item [`Message::whole`] was given.
    pub whole: String,
}

/// Where in its text a list stands, on lines of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    items: Vec<Item>,
    /// How many more the line after them counts; no such line at 0.
    more: usize,
    /// Where the list and that line end.
    end: usize,
    /// Its items are reasons ([`Message::reasons`]): a blank line goes before the count, and they
    /// go only once no names are left to cut.
    reasons: bool,
}

/// The bytes of one item, with the names it stands over.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    at: Range<usize>,
    /// How many items leaving it out leaves out.
    count: usize,
    /// Where its first line ends, before its names.
    line_end: usize,
    names: Vec<Range<usize>>,
    /// How many more than `names` the line after them counts.
    more: usize,
}

/// A line of [`Message::reasons`]: a reason over the names of the items that share it, of which
/// `more` are only counted, or with no names the line of an item alone with its reason.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reason {
    pub line: String,
    pub names: Vec<String>,
    pub more: usize,
}

impl Reason {
    /// How many items have it.
    pub fn count(&self) -> usize {
        (self.names.len() + self.more).max(1)
    }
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
            at.push(Item {
                at: start..text.len(),
                count: 1,
                line_end: text.len(),
                names: Vec::new(),
                more: 0,
            });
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
            reasons: false,
        };
        Message {
            whole: text.clone(),
            text,
            lists: vec![list],
        }
    }

    /// This message, copied as `whole`: the same text with the items its lists only count.
    pub fn whole(self, whole: String) -> Message {
        Message { whole, ..self }
    }

    /// The `reasons` in their order, one that items share set apart by blank lines, then a line that
    /// counts the `more` items of others. A box too short for them all cuts the names first, then
    /// leaves out the names and their count, then the last reasons.
    pub fn reasons(reasons: &[Reason], more: usize) -> Message {
        let (mut text, mut items) = (String::new(), Vec::new());
        let mut shared = false;
        for r in reasons {
            if !items.is_empty() {
                text.push_str(match shared || r.count() > 1 {
                    true => "\n\n",
                    false => "\n",
                });
            }
            shared = r.count() > 1;
            let start = text.len();
            text.push_str(&r.line);
            let line_end = text.len();
            let mut names = Vec::new();
            for name in &r.names {
                text.push('\n');
                let at = text.len();
                text.push_str(name);
                names.push(at..text.len());
            }
            if !names.is_empty() && r.more > 0 {
                text.push('\n');
                text.push_str(&count_line(r.more));
            }
            items.push(Item {
                at: start..text.len(),
                count: r.count(),
                line_end,
                names,
                more: r.more,
            });
        }
        if more > 0 {
            if !items.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&count_line(more));
        }
        let list = List {
            items,
            more,
            end: text.len(),
            reasons: true,
        };
        Message {
            whole: text.clone(),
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
                m.whole.push_str(after);
                m
            }
            None => frame.into(),
        }
    }

    /// This message, a blank line, then `next`.
    pub fn then(mut self, next: impl Into<Message>) -> Message {
        self.text.push_str("\n\n");
        self.whole.push_str("\n\n");
        self.and(next.into())
    }

    /// This message with `next` right behind it.
    pub fn and(mut self, next: Message) -> Message {
        let by = self.text.len();
        self.text.push_str(&next.text);
        self.whole.push_str(&next.whole);
        self.lists
            .extend(next.lists.into_iter().map(|l| l.after(by)));
        self
    }
}

impl List {
    /// This list with `by` more bytes before it.
    fn after(mut self, by: usize) -> List {
        let shift = |r: &mut Range<usize>| *r = r.start + by..r.end + by;
        for i in &mut self.items {
            shift(&mut i.at);
            i.line_end += by;
            i.names.iter_mut().for_each(shift);
        }
        self.end += by;
        self
    }
}

/// `text` with as few items of its `lists` left out as make it `fit`, each list keeping one;
/// None when it fits whole or holds nothing to leave out.
pub fn cut(text: &str, lists: &[List], fit: impl Fn(&str) -> bool) -> Option<String> {
    let most: usize = lists.iter().map(List::cuts).sum();
    if most == 0 || fit(text) {
        return None;
    }
    // The first reason left out can add a line, for their count, so those cuts are searched apart.
    let reasons: usize = lists.iter().map(List::reason_cuts).sum();
    let named = most - reasons;
    let (mut few, mut many) = match reasons == 0 || fit(&without(text, lists, named)) {
        true => (1, named),
        false => (named + 1, most),
    };
    while few < many {
        let mid = (few + many) / 2;
        match fit(&without(text, lists, mid)) {
            true => many = mid,
            false => few = mid + 1,
        }
    }
    Some(without(text, lists, few))
}

impl List {
    /// How many cuts leave its first item alone, with none of its names.
    fn cuts(&self) -> usize {
        let names: usize = self.items.iter().map(|i| i.names.len()).sum();
        self.items.len().saturating_sub(1) + names
    }

    /// How many of them, the last ones, leave out a reason.
    fn reason_cuts(&self) -> usize {
        match self.reasons {
            true => self.items.len().saturating_sub(1),
            false => 0,
        }
    }
}

/// What a cut list shows: how many of its items, and how many names of each.
struct Kept {
    items: usize,
    names: Vec<usize>,
}

/// `text` after `n` cuts. Each takes the last line of the longest run of lines, a list's items or a
/// reason's names, while one has two; then the last name of the last reason that has any; then
/// the last reason.
fn without(text: &str, lists: &[List], n: usize) -> String {
    let mut kept: Vec<Kept> = (lists.iter())
        .map(|l| Kept {
            items: l.items.len(),
            names: l.items.iter().map(|i| i.names.len()).collect(),
        })
        .collect();
    for _ in 0..n {
        let runs = (kept.iter_mut().zip(lists)).flat_map(|(k, l)| {
            let items = (!l.reasons).then_some(&mut k.items);
            items.into_iter().chain(&mut k.names)
        });
        if let Some(run) = runs.filter(|run| **run > 1).max() {
            *run -= 1;
        } else if let Some(names) = (kept.iter_mut().rev())
            .flat_map(|k| k.names.iter_mut().rev())
            .find(|names| **names > 0)
        {
            *names = 0;
        } else if let Some(k) = kept.iter_mut().rev().find(|k| k.items > 1) {
            k.items -= 1;
        }
    }
    let mut text = text.to_string();
    for (l, k) in lists.iter().zip(kept).rev() {
        let out: usize = l.items[k.items..].iter().map(|i| i.count).sum();
        if out > 0 {
            let gap = if l.reasons { "\n\n" } else { "\n" };
            let line = format!("{gap}{}", count_line(l.more + out));
            text.replace_range(l.items[k.items - 1].at.end..l.end, &line);
        }
        for (i, shown) in l.items.iter().zip(k.names).take(k.items).rev() {
            if shown == i.names.len() {
                continue;
            }
            match shown.checked_sub(1) {
                Some(last) => {
                    let line = count_line(i.more + i.names.len() - shown);
                    text.replace_range(i.names[last].end..i.at.end, &format!("\n{line}"));
                }
                None => text.replace_range(i.line_end..i.at.end, ""),
            }
        }
    }
    text
}

impl From<String> for Message {
    fn from(text: String) -> Message {
        Message {
            whole: text.clone(),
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

    /// `count` reasons over five names each, then the lines of `lone` items alone with theirs.
    fn reasons(count: usize, lone: usize) -> Message {
        let reasons: Vec<Reason> = (0..count)
            .map(|n| Reason {
                line: format!("why {n}"),
                names: items(&["a", "b", "c", "d", "e"]),
                more: 0,
            })
            .chain((0..lone).map(|n| Reason {
                line: format!("lone {n}"),
                ..Reason::default()
            }))
            .collect();
        Message::reasons(&reasons, 0)
    }

    #[test]
    fn a_short_box_keeps_every_reason_and_leaves_out_the_names() {
        let m = reasons(6, 0);
        assert_eq!(m.lines().count(), 41);
        assert_eq!(
            cut(&m, &m.lists, at_most(14)).as_deref(),
            Some("why 0\na\nand 4 more items\n\nwhy 1\n\nwhy 2\n\nwhy 3\n\nwhy 4\n\nwhy 5")
        );
    }

    #[test]
    fn a_box_too_short_for_its_reasons_counts_the_items_of_the_last_ones_on_a_line_apart() {
        let m = reasons(4, 2);
        assert_eq!(
            cut(&m, &m.lists, at_most(10)).as_deref(),
            Some("why 0\n\nwhy 1\n\nwhy 2\n\nwhy 3\n\nlone 0\nlone 1"),
            "every reason fits"
        );
        assert_eq!(
            cut(&m, &m.lists, at_most(9)).as_deref(),
            Some("why 0\n\nwhy 1\n\nwhy 2\n\nwhy 3\n\nand 2 more items")
        );
        assert_eq!(
            cut(&m, &m.lists, at_most(6)).as_deref(),
            Some("why 0\n\nwhy 1\n\nand 12 more items")
        );
        assert_eq!(
            cut(&m, &m.lists, |_| false).as_deref(),
            Some("why 0\n\nand 17 more items"),
            "one reason stays"
        );
    }

    #[test]
    fn a_reasons_names_are_cut_before_the_lines_of_items_alone_with_theirs() {
        let m = reasons(2, 2);
        assert_eq!(m.lines().last(), Some("lone 1"));
        assert_eq!(
            cut(&m, &m.lists, at_most(10)).as_deref(),
            Some("why 0\na\nand 4 more items\n\nwhy 1\na\nand 4 more items\n\nlone 0\nlone 1")
        );
        assert_eq!(
            cut(&m, &m.lists, at_most(8)).as_deref(),
            Some("why 0\na\nand 4 more items\n\nwhy 1\n\nlone 0\nlone 1")
        );
    }

    #[test]
    fn the_whole_text_follows_the_text_with_the_items_it_only_counts() {
        let m = Message::list(&items(&["a"]), 2)
            .whole("a\nb\nc".into())
            .within(|i| format!("Items:\n{i}\nEnd"));
        let m = Message::from("Why").then(m);
        assert_eq!(m, "Why\n\nItems:\na\nand 2 more items\nEnd");
        assert_eq!(m.whole, "Why\n\nItems:\na\nb\nc\nEnd");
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
