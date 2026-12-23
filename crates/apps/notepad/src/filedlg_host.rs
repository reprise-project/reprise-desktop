//! The Open and Save As dialogs as this host runs them: the places bar and its folders, the listing,
//! and what Accept and Cancel do to the document. The dialog itself is `reprisekit::controls::filedlg`; nothing here draws.

use super::*;
use crate::opening::Missing;
use reprisekit::controls::combo::{self, Combo};
use reprisekit::controls::filedlg;

const ENCODING: &str = "encoding";
/// The Encoding row with 8 px under it, as above it.
const ENCODING_ROW_H: i32 = combo::COMBO_H + 8;
/// The Encoding label sits as far below its combo's top as the Files of type label does.
const ENCODING_LABEL_DY: i32 = 3;

/// The Encoding row of Open and Save As: its label under Files of type's, its combo of `names`
/// under that field, on `selected`.
fn encoding_row(names: &[&str], selected: usize) -> Form {
    let field = Rect::new(
        filedlg::FIELD_X,
        filedlg::EXTRA_Y,
        filedlg::field_w(CLIENT.0),
        combo::COMBO_H,
    );
    let combo = Item::new(
        ENCODING,
        field,
        Control::Combo(Combo::new(names, selected, names.len())),
    );
    Form::new(vec![
        Item::label_at(
            "encoding-label",
            filedlg::ROW_LABEL_X,
            filedlg::EXTRA_Y + ENCODING_LABEL_DY,
            filedlg::FIELD_X - filedlg::ROW_LABEL_X,
            &tr!("encoding-label"),
        ),
        combo,
    ])
}

/// Where a fresh dialog starts when there is no current path: the Documents folder.
pub(crate) fn default_dir() -> PathBuf {
    reprisefs::places::dialog_start("DOCUMENTS", "Documents")
}

impl Notepad {
    /// Where a fresh dialog starts: the current document's folder, or for a copy out of a
    /// compressed folder the folder holding the archive. None for an Untitled one (or a copy
    /// that does not say), which opens where Notepad's last dialog was confirmed, else in
    /// `default_dir()`, as one whose folder is gone does.
    pub(crate) fn start_dir(&self) -> Option<PathBuf> {
        (self.path.as_deref()).and_then(reprisefs::archivecopy::dialog_folder)
    }

    fn open_at_start(&mut self, fields: Fields) -> FileDlg {
        let start = self.start_dir();
        (self.host).open_at(start.as_deref(), default_dir, fields, self.forms.text)
    }

    /// Declares the Open dialog open, on `start_dir()`, its Encoding on Auto-Detect. The listing
    /// waits for the first event, which has the icon cache.
    pub(crate) fn open_dialog(&mut self) {
        let mut dlg = self.open_at_start(Fields {
            title: tr!("title-open"),
            accept_label: tr!("open-button"),
            mode: DlgMode::Open,
            multiple: false,
            filters: vec![tr!("filter-text"), tr!("filter-all")],
        });
        let names: Vec<String> = std::iter::once(tr!("encoding-auto"))
            .chain(READ_AS.iter().map(|&(key, _)| shown_encoding(key)))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        dlg.set_extra(encoding_row(&names, 0), ENCODING_ROW_H);
        self.open = Some(dlg);
    }

    /// The encoding picked in Open, `None` for Auto-Detect.
    fn read_as(&self) -> Option<Encoding> {
        let row = (self.open.as_ref())
            .and_then(FileDlg::extra)
            .and_then(|f| f.combo_selected(ENCODING))?;
        READ_AS.get(row.checked_sub(1)?).map(|&(_, e)| e)
    }

    pub(crate) fn saveas_dialog(&mut self) {
        let mut dlg = self.open_at_start(Fields {
            title: tr!("title-save-as"),
            accept_label: tr!("save-button"),
            mode: DlgMode::Save,
            multiple: false,
            filters: vec![tr!("filter-text"), tr!("filter-all")],
        });
        let names = ENCODINGS.map(|(key, _, _)| shown_encoding(key));
        let names = names.each_ref().map(String::as_str);
        let mut row = encoding_row(&names, self.format.encoding_row());
        // A copy of a file shown a page at a time keeps its bytes.
        if self.paged.is_some() {
            row.set_enabled("encoding-label", false);
            row.set_enabled(ENCODING, false);
        }
        dlg.set_extra(row, ENCODING_ROW_H);
        let name = (self.path.as_deref())
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned());
        match name {
            Some(name) => {
                if Path::new(&name).extension().is_none() {
                    dlg.set_filter(1);
                }
                dlg.set_file_name(&name);
            }
            None => dlg.set_file_name(&format!("{}.txt", tr!("untitled"))),
        }
        self.saveas = Some(dlg);
    }

    pub(crate) fn open_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(dlg) = self.open.as_mut() else {
            return Reply::none();
        };
        let driven = (self.host).drive(dlg, &ev, &self.dialog_text, &self.forms, ctx);
        self.open_driven(driven)
    }

    /// A picked file is read into the buffer, after the save prompt when the text is unsaved and
    /// no No stands for it (a paste that lands after the No ends it). Cancel leaves `pending`
    /// alone (any action has run by the time Open is up) and keeps the text No would have
    /// discarded.
    pub(crate) fn open_driven(&mut self, driven: Driven) -> Reply {
        let path = match driven {
            Driven::Reply(r) => return *r,
            Driven::Picked(path) => path,
            Driven::Cancelled => {
                self.open = None;
                self.discarding = None;
                return Reply::redraw_all();
            }
        };
        let read_as = self.read_as();
        let no = self.discarding.as_ref();
        if no.is_some_and(|no| no.covers(self.edit.lines())) {
            return self.open_picked(path, read_as);
        }
        self.confirm_then(PendingAction::Pick(path, read_as))
    }

    pub(crate) fn open_picked(&mut self, path: PathBuf, read_as: Option<Encoding>) -> Reply {
        self.open_file(path, read_as, Missing::Fails);
        Reply::redraw_all()
    }

    /// Replace the buffer with `text`, saved as `path` (`None` is Untitled) with `stamp`, and
    /// close the Open dialog if it is up.
    pub(crate) fn show_document(
        &mut self,
        text: &str,
        format: Format,
        path: Option<PathBuf>,
        stamp: Option<Stamp>,
    ) {
        if let Some(p) = &path {
            self.recent.record(p);
        }
        self.edit = MultiEdit::new(&format.line_end.to_edit(text));
        self.paged = None;
        self.format = format;
        self.view = View::default();
        self.stamped_anew(stamp);
        self.adopt_origin(path.as_deref());
        self.path = path;
        self.open = None;
        self.sync_menus();
    }

    pub(crate) fn saveas_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(dlg) = self.saveas.as_mut() else {
            return Reply::none();
        };
        let driven = (self.host).drive(dlg, &ev, &self.dialog_text, &self.forms, ctx);
        self.saveas_driven(driven)
    }

    /// A picked name is written, after the replace prompt when another file has it. Cancel drops
    /// any pending action: Save As is where an Untitled document's Yes on the save prompt waits.
    pub(crate) fn saveas_driven(&mut self, driven: Driven) -> Reply {
        let path = match driven {
            Driven::Reply(r) => return *r,
            Driven::Picked(path) => path,
            Driven::Cancelled => {
                self.close_saveas();
                self.pending.cancelled();
                return Reply::redraw_all();
            }
        };
        // The document's own path is what Save As opened on, so it is not "another" file, but for
        // what another program wrote there. A file shown a page at a time tells that by itself.
        let own = self.path.as_deref() == Some(&path);
        let unchanged = (own && self.paged.is_none()).then_some(self.stamp);
        let format = self.saveas_format();
        self.saveas_look(path, format, unchanged, !own)
    }

    /// Save As goes, and the overwrite question it raised with it.
    pub(crate) fn close_saveas(&mut self) {
        self.saveas = None;
        self.asks.withdraw(|ask| matches!(ask, Ask::Overwrite(_)));
    }

    /// The format picked in Save As's Encoding combo.
    fn saveas_format(&self) -> Format {
        let picked = (self.saveas.as_ref())
            .and_then(FileDlg::extra)
            .and_then(|f| f.combo_selected(ENCODING));
        picked.map_or(self.format, |row| self.format.with_encoding_row(row))
    }

    /// Write the document to `path` in the encoding picked in Save As and adopt both: Save As's
    /// accept once nothing stands in its way.
    pub(crate) fn saveas_write(&mut self, path: PathBuf) -> Reply {
        let format = self.saveas_format();
        self.saveas_write_in(path, format)
    }

    /// Save As's write in `format`; one that cannot hold the text asks over Save As first.
    pub(crate) fn saveas_write_in(&mut self, path: PathBuf, format: Format) -> Reply {
        self.saveas_look(path, format, None, false)
    }

    /// Save As's look at `path` on the save job, then its write in `format` of a document shown
    /// whole whose text `format` holds; a file no longer as `unchanged` stamps it asks first, and
    /// with `taken` another file having the name does.
    fn saveas_look(
        &mut self,
        path: PathBuf,
        format: Format,
        unchanged: Option<Option<Stamp>>,
        taken: bool,
    ) -> Reply {
        let bytes = match self.paged.is_none() && format.holds(self.edit.lines()) {
            true => encode(self.edit.lines(), format),
            false => None,
        };
        let look = crate::saving::Look {
            path: path.clone(),
            unchanged,
            rescued: self.rescued.as_ref().map(|r| r.path().to_path_buf()),
            read_only: true,
            taken,
            bytes,
        };
        match self.start_save(crate::saving::Kind::SaveAs(format), look, SAVEAS) {
            Some(found) => self.saveas_found(path, format, found),
            None => Reply::redraw_all(),
        }
    }

    /// What Save As's job found at `path`: a box over Save As, the copy of a file shown a page at
    /// a time, or the write adopted and the action waiting on it run.
    pub(crate) fn saveas_found(
        &mut self,
        path: PathBuf,
        format: Format,
        found: crate::saving::Found,
    ) -> Reply {
        use crate::saving::Found;
        match found {
            Found::Recovery => {
                let text = tr!("saveas-recovery-file", path = path.display().to_string());
                let b = ok_box(text, self.warn_icon.clone())
                    .sounding(repriseapp::sound::Event::Warning);
                self.asks.ask_over(SAVEAS, b, Ask::Error);
            }
            Found::ReadOnly(why) => {
                let b = self.read_only_box(&path, why);
                self.asks.ask_over(SAVEAS, b, Ask::Error);
            }
            // A removed file leaves nothing to write over, unless it is back by now.
            Found::Changed(None) => return self.saveas_look(path, format, None, true),
            Found::Taken | Found::Changed(Some(_)) => {
                let b = self.overwrite_box(&path);
                self.asks.ask_over(SAVEAS, b, Ask::Overwrite(path));
            }
            Found::Cancelled => {}
            Found::Clear if self.paged.is_some() => {
                return self.saveas_paged(path).unwrap_or_else(Reply::redraw_all);
            }
            Found::Clear => {
                let b = self.unheld_box(&path, format);
                self.asks.ask_over(SAVEAS, b, Ask::Unheld(Some(path)));
            }
            Found::Written(Ok(()), stamp) => {
                self.recent.record(&path);
                self.format = format;
                self.stamp = stamp;
                self.adopt_origin(None);
                self.path = Some(path);
                self.edit.mark_saved();
                self.forget_rescued();
                self.close_saveas();
                return match self.pending.saved(true) {
                    Some(action) => self.run_pending(action),
                    None => Reply::redraw_all(),
                };
            }
            Found::Written(Err(e), _) => self.save_failed(&path, &e),
        }
        Reply::redraw_all()
    }

    /// The "already exists" prompt: warning triangle, full path, Yes / No with No the default.
    /// Yes (Y) writes over the file; No (N), Escape and the close box go back to Save As with the
    /// file untouched.
    pub(crate) fn overwrite_box(&self, path: &Path) -> MsgBox {
        MsgBox::new(
            tr!("title-save-as"),
            msgbox::Fields {
                text: tr!("overwrite", path = path.display().to_string()),
                icon: self.warn_icon.clone(),
                buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                default: 1,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
    }
}
