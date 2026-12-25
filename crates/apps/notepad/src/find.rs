//! Find, Replace and the not-found box.

use super::*;
use reprisekit::controls::form;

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

impl Notepad {
    pub(crate) fn find_next(&mut self) -> bool {
        let Some((query, opts)) = self.last_query.clone() else {
            return false;
        };
        // From the selection's far end, so a repeat does not find the match already selected.
        if let Some(found) = self.find_paged(&query, &opts) {
            return found;
        }
        let (start, end) = self.edit.selection();
        let from = if opts.down { end } else { start };
        let lines = self.edit.lines();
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

    /// Opens [`FIND`] or [`REPLACE_WIN`] with the last strings, in the other's place. One that is
    /// open keeps what was typed in it and is returned, for the host to bring it forward.
    pub(crate) fn open_finder(&mut self, win: WinId) -> Option<WinId> {
        if let Some(f) = self.finder_form_mut(win) {
            finddlg::focus_query(f);
            return Some(win);
        }
        let new = || (String::new(), multiedit::FindOpts { match_case: false, down: true });
        let (query, opts) = self.last_query.clone().unwrap_or_else(new);
        let (match_case, down) = (opts.match_case, opts.down);
        let form = if win == FIND {
            finddlg::find_form(&finddlg::FindFields { query, match_case, down })
        } else {
            let with = self.last_with.clone();
            finddlg::replace_form(&finddlg::ReplaceFields { query, with, match_case })
        };
        self.finder = Some((win, form));
        None
    }

    /// `win`'s, None while the other one or neither is open.
    pub(crate) fn finder_form_mut(&mut self, win: WinId) -> Option<&mut Form> {
        self.finder.as_mut().filter(|(w, _)| *w == win).map(|(_, f)| f)
    }

    pub(crate) fn notfound_box(&self, query: &str) -> MsgBox {
        self.info_box(reprisekit::kit_tr!("find-not-found", text = query))
    }

    pub(crate) fn finder_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Key(k) = &ev
            && let Some(r) = self.accel(k, ctx)
        {
            return r;
        }
        let Some(form) = self.finder_form_mut(win) else {
            return Reply::none();
        };
        match ev {
            Event::CloseRequest => {
                self.finder = None;
                Reply::redraw_all()
            }
            Event::Blink => {
                form.blink(ctx.caret_on);
                Reply::redraw()
            }
            ev => match form_input(form, &ev, ctx) {
                Some(out) => self.finder_outcome(out, ctx),
                None => Reply::none(),
            },
        }
    }

    /// What the open form looks for, kept for the next search. Replace always searches down.
    fn take_query(&mut self) -> Option<(String, multiedit::FindOpts)> {
        let (win, f) = self.finder.as_ref()?;
        let match_case = f.checked(finddlg::MATCH_CASE).expect("a check box");
        let opts =
            multiedit::FindOpts { match_case, down: f.checked(finddlg::DOWN).unwrap_or(true) };
        if *win == REPLACE_WIN {
            self.last_with = f.edit_text(finddlg::WITH).into();
        }
        self.last_query = Some((f.edit_text(finddlg::QUERY).into(), opts));
        self.last_query.clone()
    }

    pub(crate) fn finder_outcome(&mut self, out: form::Event, ctx: &Ctx) -> Reply {
        match out {
            form::Event::Cancel | form::Event::Pressed(form::CANCEL) => {
                self.finder = None;
                Reply::redraw_all()
            }
            form::Event::Default | form::Event::Pressed(finddlg::FIND_NEXT) => {
                self.take_query();
                if self.find_next() {
                    self.scroll_to_caret(ctx);
                }
                Reply::redraw_all()
            }
            form::Event::Pressed(finddlg::REPLACE) => {
                if let Some((query, opts)) = self.take_query()
                    && self.replace_once(&query, &self.last_with.clone(), opts.match_case)
                {
                    self.scroll_to_caret(ctx);
                }
                Reply::redraw_all()
            }
            form::Event::Pressed(finddlg::REPLACE_ALL) => {
                if let Some((query, opts)) = self.take_query() {
                    let count = self.replace_every(&query, &self.last_with.clone(), &opts);
                    if count > 0 {
                        self.scroll_to_caret(ctx);
                        let b = self.info_box(tr!("replaced", count = count));
                        self.ask(b, Ask::Replaced);
                    } else if !self.edit.is_read_only() {
                        let b = self.notfound_box(&query);
                        self.ask(b, Ask::NotFound);
                    }
                }
                Reply::redraw_all()
            }
            form::Event::Changed(finddlg::QUERY) => {
                if let Some((_, f)) = &mut self.finder {
                    sync_actions(f);
                }
                Reply::redraw()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }
}
