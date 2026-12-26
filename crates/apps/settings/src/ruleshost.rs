//! The Window Rules page's buttons and its rule dialog.

use crate::apply::row_now;
use crate::registry::Page;
use crate::{SettingsApp, ruledlg, rulespage, windowrules};
use repriseapp::keys::dialog_input;
use repriseapp::listjob::landed;
use repriseapp::{Ctx, Event, Reply};
use reprisekit::tr;

impl SettingsApp {
    pub(crate) fn rules_button(&mut self, id: &str) -> Reply {
        let page = &mut self.sheet.pages[Page::WindowRules.index()];
        match id {
            rulespage::ADD => return self.open_rule(None),
            rulespage::EDIT => {
                return match rulespage::picked(page) {
                    Some(row) => self.open_rule(Some(row)),
                    None => Reply::none(),
                };
            }
            _ => {}
        }
        let rules = &mut self.want.window_rules;
        let done = match id {
            rulespage::REMOVE => rulespage::remove(page, rules),
            rulespage::UP => rulespage::shift(page, rules, -1),
            rulespage::DOWN => rulespage::shift(page, rules, 1),
            _ => false,
        };
        if done {
            self.sync_apply();
        }
        Reply::redraw()
    }

    pub(crate) fn rules_picked(&mut self) -> Reply {
        let page = &mut self.sheet.pages[Page::WindowRules.index()];
        rulespage::fill(page, &self.want.window_rules, None);
        Reply::redraw()
    }

    /// `None` for a new rule.
    fn open_rule(&mut self, row: Option<usize>) -> Reply {
        let rule = row.and_then(|i| self.want.window_rules.get(i));
        if row.is_some() && rule.is_none() {
            return Reply::none();
        }
        let on = row.zip(rule.cloned());
        let outputs = ruledlg::screens(self.display.model.heads());
        self.rule_dlg = Some((ruledlg::RuleDialog::new(rule, outputs), on));
        self.open_windows = self.spawn_outside(|| {
            let found = reprisebus::tray::windows_by_app().unwrap_or_else(|e| {
                log::warn!("open windows: {e}");
                Vec::new()
            });
            (found.into_iter()).filter(|w| w.button).map(|w| (w.app_id, w.title)).collect()
        });
        Reply::redraw_all()
    }

    pub(crate) fn open_windows_done(&mut self) -> bool {
        let Some(ids) = landed(&mut self.open_windows, Vec::new) else {
            return false;
        };
        match self.rule_dlg.as_mut() {
            Some((d, _)) => {
                d.offer_windows(ids);
                true
            }
            None => false,
        }
    }

    pub(crate) fn rule_dlg_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some((d, _)) = self.rule_dlg.as_mut() else {
            return Reply::none();
        };
        let ev = dialog_input(&mut d.form, &ev, ctx);
        let out = d.event(ev);
        match out {
            ruledlg::Outcome::None => Reply::none(),
            ruledlg::Outcome::Redraw => Reply::redraw(),
            ruledlg::Outcome::Cancel => {
                self.rule_dlg = None;
                self.open_windows = None;
                Reply::redraw_all()
            }
            ruledlg::Outcome::Accept(rule) => {
                let on = self.rule_dlg.take().and_then(|(_, on)| on);
                self.open_windows = None;
                let rules = &mut self.want.window_rules;
                let at = match &on {
                    None => {
                        rules.push(rule);
                        rules.len() - 1
                    }
                    Some((i, was)) => match row_now(was, *i, rules) {
                        Some(i) => {
                            rules[i] = rule;
                            i
                        }
                        // An OK that changes nothing, or what the file changed too, is no clash.
                        None => {
                            if *was != rule && !rules.contains(&rule) {
                                let list = windowrules::KEY.name;
                                self.fail(&tr!("model-list-changed", list = list));
                            }
                            return Reply::redraw_all();
                        }
                    },
                };
                let page = &mut self.sheet.pages[Page::WindowRules.index()];
                rulespage::fill(page, rules, Some(at));
                self.sync_apply();
                Reply::redraw_all()
            }
        }
    }
}
