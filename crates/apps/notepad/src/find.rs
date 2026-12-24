//! Find, Replace and the not-found box.

use super::*;

/// Find Next and the Replace buttons act only on a non-empty query.
fn sync_actions(f: &mut Form) {
    let live = !Notepad::field(f, finddlg::QUERY).is_empty();
    for id in [finddlg::FIND_NEXT, finddlg::REPLACE, finddlg::REPLACE_ALL] {
        if let Some(i) = f.index_of(id)
            && let Control::Button { enabled, .. } = &mut f.items[i].control
        {
            *enabled = live;
        }
    }
}

fn checked(f: &Form, id: &str) -> bool {
    f.checked(id).expect("a check box or radio")
}

/// Replace has no direction: it always searches down.
fn replace_query(f: &Form) -> (String, multiedit::FindOpts) {
    let match_case = checked(f, finddlg::MATCH_CASE);
    let query = Notepad::field(f, finddlg::QUERY);
    (
        query,
        multiedit::FindOpts {
            match_case,
            down: true,
        },
    )
}

impl Notepad {
    pub(crate) fn find_next(&mut self) -> bool {
        let Some((query, opts)) = self.last_query.clone() else {
            return false;
        };
        // Search onward from the selection's far end, so a repeat does
        // not keep finding the match already selected.
        if let Some(found) = self.find_paged(&query, &opts) {
            return found;
        }
        let (start, end) = self.edit.selection();
        let from = if opts.down { end } else { start };
        let lines = self.edit.lines();
        // Past the last match the search goes on from the other end of the text.
        let around = match opts.down {
            true => multiedit::Pos { line: 0, col: 0 },
            false => multiedit::Pos {
                line: lines.len().saturating_sub(1),
                col: lines.last().map_or(0, String::len),
            },
        };
        let hit = multiedit::find(lines, &query, from, &opts)
            .or_else(|| multiedit::find(lines, &query, around, &opts));
        match hit {
            Some((s, e)) => {
                self.edit.select(s, e);
                true
            }
            None => {
                let b = self.notfound_box(&query);
                self.ask(b, Ask::NotFound);
                false
            }
        }
    }

    pub(crate) fn replace_once(&mut self, query: &str, with: &str, match_case: bool) -> bool {
        let selected = self.edit.selected_text();
        let matches = if match_case {
            selected == query
        } else {
            selected.to_lowercase() == query.to_lowercase()
        };
        if matches {
            self.edit.paste(with);
        }
        self.find_next();
        matches
    }

    pub(crate) fn replace_every(
        &mut self,
        query: &str,
        with: &str,
        o: &multiedit::FindOpts,
    ) -> usize {
        self.edit.replace_all(query, with, o)
    }

    /// Opens Replace in Find's place with the last Find what and Replace with; an open Replace
    /// keeps what was typed in it, takes the keyboard in Find what with it selected, and is
    /// returned for the host to bring forward.
    pub(crate) fn open_replace(&mut self) -> Option<WinId> {
        if let Some(f) = &mut self.replace {
            finddlg::focus_query(f);
            return Some(REPLACE_WIN);
        }
        self.find = None;
        let query = self
            .last_query
            .as_ref()
            .map(|(q, _)| q.clone())
            .unwrap_or_default();
        let match_case = self.last_query.as_ref().is_some_and(|(_, o)| o.match_case);
        self.replace = Some(finddlg::replace_form(&finddlg::ReplaceFields {
            query,
            with: self.last_with.clone(),
            match_case,
        }));
        None
    }

    /// Opens Find in Replace's place; an open Find keeps what was typed in it, takes the
    /// keyboard in Find what with it selected, and is returned for the host to bring forward.
    pub(crate) fn open_find(&mut self) -> Option<WinId> {
        if let Some(f) = &mut self.find {
            finddlg::focus_query(f);
            return Some(FIND);
        }
        self.replace = None;
        let query = self
            .last_query
            .as_ref()
            .map(|(q, _)| q.clone())
            .unwrap_or_default();
        let down = self
            .last_query
            .as_ref()
            .map(|(_, o)| o.down)
            .unwrap_or(true);
        let match_case = self.last_query.as_ref().is_some_and(|(_, o)| o.match_case);
        self.find = Some(finddlg::find_form(&finddlg::FindFields {
            query,
            match_case,
            down,
        }));
        None
    }

    pub(crate) fn notfound_box(&self, query: &str) -> MsgBox {
        ok_box(
            reprisekit::kit_tr!("find-not-found", text = query),
            self.info_icon.clone(),
        )
    }

    pub(crate) fn find_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Key(k) = &ev
            && let Some(r) = self.accel(k, ctx)
        {
            return r;
        }
        let Some(form) = self.find.as_mut() else {
            return Reply::none();
        };
        match ev {
            Event::CloseRequest => {
                self.find = None;
                Reply::redraw_all()
            }
            Event::Blink => {
                form.blink(ctx.caret_on);
                Reply::redraw()
            }
            ev => match form_input(form, &ev, ctx) {
                Some(out) => self.find_outcome(out, ctx),
                None => Reply::none(),
            },
        }
    }

    pub(crate) fn find_outcome(&mut self, out: form::Event, ctx: &Ctx) -> Reply {
        match out {
            form::Event::Cancel | form::Event::Pressed(finddlg::CANCEL) => {
                self.find = None;
                Reply::redraw_all()
            }
            form::Event::Default | form::Event::Pressed(finddlg::FIND_NEXT) => {
                if let Some(f) = &self.find {
                    let query = Notepad::field(f, finddlg::QUERY);
                    let match_case = checked(f, finddlg::MATCH_CASE);
                    let down = checked(f, finddlg::DOWN);
                    self.last_query = Some((query, multiedit::FindOpts { match_case, down }));
                }
                if self.find_next() {
                    self.scroll_to_caret(ctx);
                }
                Reply::redraw_all()
            }
            form::Event::Changed(finddlg::QUERY) => {
                if let Some(f) = &mut self.find {
                    sync_actions(f);
                }
                Reply::redraw()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    pub(crate) fn replace_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Key(k) = &ev
            && let Some(r) = self.accel(k, ctx)
        {
            return r;
        }
        let Some(form) = self.replace.as_mut() else {
            return Reply::none();
        };
        match ev {
            Event::CloseRequest => {
                self.replace = None;
                Reply::redraw_all()
            }
            Event::Blink => {
                form.blink(ctx.caret_on);
                Reply::redraw()
            }
            ev => match form_input(form, &ev, ctx) {
                Some(out) => self.replace_outcome(out, ctx),
                None => Reply::none(),
            },
        }
    }

    pub(crate) fn replace_outcome(&mut self, out: form::Event, ctx: &Ctx) -> Reply {
        match out {
            form::Event::Cancel | form::Event::Pressed(finddlg::CANCEL) => {
                self.replace = None;
                Reply::redraw_all()
            }
            form::Event::Default | form::Event::Pressed(finddlg::FIND_NEXT) => {
                if let Some(f) = &self.replace {
                    self.last_query = Some(replace_query(f));
                    self.last_with = Notepad::field(f, finddlg::WITH);
                }
                if self.find_next() {
                    self.scroll_to_caret(ctx);
                }
                Reply::redraw_all()
            }
            form::Event::Pressed(finddlg::REPLACE) => {
                let mut hit = false;
                if let Some(f) = &self.replace {
                    let (query, opts) = replace_query(f);
                    let with = Notepad::field(f, finddlg::WITH);
                    let match_case = opts.match_case;
                    self.last_query = Some((query.clone(), opts));
                    self.last_with = with.clone();
                    hit = self.replace_once(&query, &with, match_case);
                }
                if hit {
                    self.scroll_to_caret(ctx);
                }
                Reply::redraw_all()
            }
            form::Event::Pressed(finddlg::REPLACE_ALL) => {
                if let Some(f) = &self.replace {
                    let (query, opts) = replace_query(f);
                    let with = Notepad::field(f, finddlg::WITH);
                    let count = self.replace_every(&query, &with, &opts);
                    if count > 0 {
                        self.scroll_to_caret(ctx);
                        let b = ok_box(tr!("replaced", count = count), self.info_icon.clone());
                        self.ask(b, Ask::Replaced);
                    } else if !self.edit.is_read_only() {
                        let b = self.notfound_box(&query);
                        self.ask(b, Ask::NotFound);
                    }
                    self.last_query = Some((query, opts));
                    self.last_with = with;
                }
                Reply::redraw_all()
            }
            form::Event::Changed(finddlg::QUERY) => {
                if let Some(f) = &mut self.replace {
                    sync_actions(f);
                }
                Reply::redraw()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }
}
