//! New > Shortcut's wizard over the folder window, or alone for the desktop
//! (`--new-shortcut DIR`): the kit's `newshortcut` pages, Browse... in the file dialog child
//! (`PROGRAM_BROWSE`, as Open With's), and the launcher written as a New's item.

use reprisekit::tr;
use std::path::PathBuf;
use std::rc::Rc;

use repriseapp::filedlg::{Driven, RESOLVE_WAIT};
use repriseapp::iconjobs::IconWaits;
use repriseapp::listjob::Job;
use repriseapp::{Ctx, Event, Reply};
use reprisefs::apps::AppEntry;
use reprisefs::deadline::{self, Gate};
use reprisefs::newshortcut::{self, Target};
use reprisekit::controls::filedlg::{DlgMode, Fields};
use reprisekit::controls::form;
use reprisekit::controls::newshortcut::{NewShortcut, Outcome, Picked};
use reprisekit::icontheme::IconCache;
use reprisekit::metrics::ControlMetrics;

use crate::Explorer;
use crate::acting::Action;
use crate::dialogs::{Dialog, ProgramBrowse};

/// The wizard that is up: its pages, the folder it writes into and the programs its list shows.
pub struct ShortcutWizard {
    pub dir: PathBuf,
    pub wizard: NewShortcut,
    pub apps: Vec<AppEntry>,
    /// The target Next read, which Finish writes.
    pub target: Option<Target>,
    pub browse: Option<ProgramBrowse>,
    /// The list's icons still decoding.
    pub waits: IconWaits,
}

impl ShortcutWizard {
    /// The list's icons at `cm`'s size, stand-ins while they decode off the loop.
    pub fn wear_icons(&mut self, icons: &mut IconCache, cm: &ControlMetrics) {
        self.waits = IconWaits::default();
        let px = reprisekit::controls::listbox::icon_px(cm);
        let shown = (self.apps.iter())
            .map(|a| self.waits.first(icons, &[a.icon.as_deref()?], px).map(Rc::new))
            .collect();
        self.wizard.set_icons(shown);
    }
}

impl Explorer {
    /// New > Shortcut in the place on view.
    pub fn new_shortcut(&mut self, ctx: &mut Ctx) -> Reply {
        match self.place.path().filter(|_| !self.place.read_only()) {
            Some(dir) => self.new_shortcut_in(dir, ctx),
            None => Reply::none(),
        }
    }

    pub fn new_shortcut_in(&mut self, dir: PathBuf, ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        let mut apps: Vec<AppEntry> =
            (self.app_index.iter()).filter(|a| a.shown).cloned().collect();
        apps.sort_by_cached_key(|a| reprisekit::names::natural_key(&a.name));
        let labels = reprisefs::apps::shown_names(&apps, &(0..apps.len()).collect::<Vec<_>>());
        let mut w = ShortcutWizard {
            dir,
            wizard: NewShortcut::new(labels, &self.forms),
            apps,
            target: None,
            browse: None,
            waits: IconWaits::default(),
        };
        w.wear_icons(&mut ctx.icons, &self.forms.controls());
        self.raise(Dialog::NewShortcut(Box::new(w)))
    }

    /// What the wizard's form answered.
    pub(crate) fn new_shortcut_answered(&mut self, out: form::Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::NewShortcut(w)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        match w.wizard.event(out, &self.forms) {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Cancel => self.dismiss_up(ctx),
            Outcome::Browse => {
                let dir = w.dir.clone();
                let mut host = self.dialog_host();
                let fields = Fields {
                    title: tr!("browse"),
                    accept_label: reprisekit::kit_tr!("open"),
                    filters: vec![tr!("new-shortcut-answered-all-files")],
                    mode: DlgMode::Open,
                };
                let dlg = host.open(&dir, fields, self.forms.text);
                if let Some(Dialog::NewShortcut(w)) = self.dialogs.up_mut() {
                    w.browse = Some(ProgramBrowse { host, dlg });
                }
                Reply::redraw_all()
            }
            Outcome::Next => {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                let read = match w.wizard.picked() {
                    Some(Picked::Program(i)) => match w.apps.get(i) {
                        Some(app) => Ok(Target::App(Box::new(app.clone()))),
                        None => return Reply::none(),
                    },
                    Some(Picked::Typed(text)) => {
                        let text = text.to_string();
                        let read = move || newshortcut::read_typed(&text, home.as_deref());
                        (Job::spawn(None, read).wait(RESOLVE_WAIT))
                            .unwrap_or_else(|| Err(deadline::not_responding(false, false)))
                    }
                    None => return Reply::none(),
                };
                match read {
                    Ok(target) => {
                        let offered = target.default_name();
                        w.wizard.named(&offered, &self.forms);
                        let web = match &target {
                            Target::Web(url) => Some(url.clone()),
                            _ => None,
                        };
                        w.target = Some(target.clone());
                        match web {
                            Some(url) => self.fetch_title(url, offered, ctx),
                            None => self.check_target(target, ctx),
                        }
                        Reply::redraw()
                    }
                    Err(why) => {
                        w.wizard.refuse(&why, &self.forms);
                        Reply::redraw()
                    }
                }
            }
            Outcome::Finish => {
                let Some(Dialog::NewShortcut(w)) = self.take_up() else {
                    return Reply::none();
                };
                self.write_shortcut(*w, ctx)
            }
        }
    }

    /// Back to the first page, which says why, when no click would start a launcher of `target`.
    fn check_target(&mut self, target: Target, ctx: &Ctx) {
        let terminal = repriseconf::current().terminal.clone();
        self.spawn_read_job(ctx, move || {
            let refused = target.refused(&terminal);
            Box::new(move |ex: &mut Explorer, _: &mut Ctx| match (refused, ex.dialogs.up_mut()) {
                (Some(why), Some(Dialog::NewShortcut(w))) if w.target == Some(target) => {
                    w.wizard.refuse(&why, &ex.forms);
                    Reply::redraw_all()
                }
                _ => Reply::none(),
            })
        });
    }

    /// The page title of web address `url` read on a listing thread, which then names the shortcut
    /// in place of `offered` unless the wizard moved on or the name was edited.
    fn fetch_title(&mut self, url: String, offered: String, ctx: &Ctx) {
        self.spawn_read_job(ctx, move || {
            let title = newshortcut::page_title(&url);
            Box::new(move |ex: &mut Explorer, _: &mut Ctx| {
                let Some(title) = title else {
                    return Reply::none();
                };
                if let Some(Dialog::NewShortcut(w)) = ex.dialogs.up_mut()
                    && w.target == Some(Target::Web(url))
                    && w.wizard.offer_name(&offered, &title)
                {
                    return Reply::redraw_all();
                }
                Reply::none()
            })
        });
    }

    /// The launcher Finish asked for, written on a listing thread, then selected and recorded for
    /// Undo as a New. The wizard's last page named it, so no rename begins.
    fn write_shortcut(&mut self, w: ShortcutWizard, ctx: &mut Ctx) -> Reply {
        self.app_index.ready();
        let name = w.wizard.name().to_string();
        let icon = match &w.target {
            Some(Target::Web(url)) if newshortcut::is_http(url) => {
                newshortcut::browser_icon(&self.app_index)
            }
            Some(Target::Command(cmd)) => newshortcut::command_icon(cmd, &self.app_index),
            _ => None,
        };
        let launcher = |t: &Target| t.launcher(&name, icon.as_deref());
        let Some(text) = w.target.as_ref().and_then(launcher) else {
            return self.message_box(
                &reprisekit::controls::newshortcut::title(),
                tr!("new-shortcut-write-shortcut-a-shortcut-cannot-hold-that-name"),
                ctx,
            );
        };
        let dir = w.dir;
        let make = move |gate: &Gate| {
            if !gate.change(&dir) {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            newshortcut::write(&dir, &name, &text)
        };
        let since = Some(self.touches);
        self.act_undoably(
            ctx,
            Action::changes(tr!("new-shortcut-write-shortcut-new-shortcut")),
            move |gate| crate::fileops::new_undoably(|| make(gate)),
            move |ex, made, ctx| {
                let name = tr!("new-shortcut-write-shortcut-the-shortcut");
                ex.item_made(&name, made, (false, since), ctx)
            },
        )
    }

    /// The wizard's Browse... picker: Open puts the picked file in the location field.
    pub(crate) fn shortcut_browse_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::NewShortcut(w)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        let Some(b) = w.browse.as_mut() else {
            return Reply::none();
        };
        let driven =
            b.host.drive_keeping(&mut b.dlg, &ev, &self.dialog_text, &self.forms, ctx, |_| {
                |_: &reprisefs::listing::Item| true
            });
        match driven {
            Driven::Reply(r) => *r,
            Driven::Cancelled => {
                w.browse = None;
                Reply::redraw_all()
            }
            Driven::Picked(path) => {
                w.browse = None;
                w.wizard.set_location(&path.to_string_lossy());
                Reply::redraw_all()
            }
        }
    }
}

/// The file dialog a host keeps for Browse..., Open With's or the wizard's.
pub(crate) fn picker_of(d: &Dialog) -> Option<&ProgramBrowse> {
    match d {
        Dialog::ChooseProgram(cp) => cp.browse.as_ref(),
        Dialog::NewShortcut(w) => w.browse.as_ref(),
        _ => None,
    }
}

pub(crate) fn picker_of_mut(d: &mut Dialog) -> Option<&mut ProgramBrowse> {
    match d {
        Dialog::ChooseProgram(cp) => cp.browse.as_mut(),
        Dialog::NewShortcut(w) => w.browse.as_mut(),
        _ => None,
    }
}
