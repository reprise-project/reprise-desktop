//! Every box leaves the same way by its close box as by Escape ([`Explorer::dismiss`]).

use super::*;
use crate::dialogs::{Asks, Confirm};
use crate::tests::key_in;
use repriseapp::Event;
use reprisebus::testsession::TestDir as _;
use reprisefs::progress::{Asked, Meter};
use std::sync::Arc;

#[derive(Debug, PartialEq)]
struct Left {
    up: Option<String>,
    boxes: usize,
    undo: Option<reprisefs::undo::Label>,
    acting: usize,
    connection: bool,
    put: bool,
    job_waits: Option<bool>,
    kept: Option<String>,
}

struct Raised {
    _dir: tempfile::TempDir,
    ex: Explorer,
    ctx: repriseapp::Ctx,
    meter: Option<Arc<Meter>>,
    kept: Option<PathBuf>,
    _steps: Option<std::sync::mpsc::Sender<reprisefs::netshare::mount::Step>>,
}

/// The row of the table each box kind is raised by. A new kind does not compile until it has
/// one; the kinds without a window have none, since nothing can close them.
fn row(d: &Dialog) -> Option<usize> {
    Some(match d {
        Dialog::Message { .. } => 0,
        Dialog::Confirm(_) => 1,
        Dialog::Replace(_) => 2,
        Dialog::ChooseProgram(_) => 3,
        Dialog::AttrConfirm(_) => 4,
        Dialog::Advanced { .. } => 5,
        Dialog::ChangeIcon { .. } => 6,
        Dialog::About(..) => 7,
        Dialog::Browse(_) => 8,
        Dialog::Unlock(..) => 9,
        Dialog::BatchRename(_) => 10,
        Dialog::Connect(_) => 11,
        Dialog::Login(_) => 12,
        Dialog::Question { .. } => 13,
        Dialog::AddFavorite(_) => 14,
        Dialog::Organize(_) => 15,
        Dialog::NewShortcut(_) => 16,
        Dialog::ChooseDetails(_) => 17,
        Dialog::SortPhotos(_) => 18,
        Dialog::Paste(_) | Dialog::Reading(_) => return None,
    })
}

/// The box of row `i` up over a folder holding a.txt, b.txt and sub; `None` past the last row.
fn raise(i: usize) -> Option<Raised> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (dir.path().join("src"), dir.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d.join("sub")).expect("mkdir");
        std::fs::write(d.join("a.txt"), "old").expect("write");
        std::fs::write(d.join("b.txt"), "b").expect("write");
    }
    std::fs::write(src.join("a.txt"), "new").expect("write");
    let mut ctx = test_ctx();
    let (mut ex, steps) = match i {
        12 | 13 => {
            let (ex, tx) = crate::shares::tests::connecting("smb://nas/private", &mut ctx);
            (ex, Some(tx))
        }
        _ => (crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx), None),
    };
    let (mut meter, mut kept) = (None, None);
    let subject = reprisekit::controls::filesheet::Subject::Folder;
    match i {
        0 => drop(ex.message_box("Explorer", "x", &mut ctx)),
        1 => {
            let m = Arc::new(Meter::default());
            m.decide(reprisefs::progress::Decision::Pending);
            ex.ask_failed(Asked::new(m.clone()), "Error", "x".into(), &mut ctx);
            meter = Some(m);
        }
        2 => {
            ex.put_all(&[src.join("a.txt")], &dest, DropOp::Copy, None, &mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
            kept = Some(dest.join("a.txt"));
        }
        3 => drop(ex.choose_program_for(&dest.join("a.txt"), None, &mut ctx)),
        4 => {
            let form = crate::props_dialog::attr_form(
                &reprisefs::props::AttrMoves::default(),
                Some(true),
                subject,
            );
            ex.raise(Dialog::AttrConfirm(crate::props_dialog::AttrConfirm {
                set: None,
                moves: crate::props_dialog::Moves { hidden: Some(true), ..Default::default() },
                close: false,
                form,
            }));
        }
        5 => drop(ex.advanced_attributes(subject, None, &mut ctx)),
        6 => {
            let list = reprisekit::controls::iconlist::IconList::new(Vec::new(), Vec::new(), None);
            let form = reprisekit::controls::filesheet::change_icon_form("hicolor", list, true);
            ex.raise(Dialog::ChangeIcon { form, name: "sub".into(), waits: Default::default() });
        }
        7 => drop(ex.about_box(&mut ctx)),
        8 => {
            ex.sv.selection.set_only(Some(0));
            ex.open_browse(crate::browse::Pick::Copy, &mut ctx);
        }
        9 => {
            let u = repriseapp::unlock::Unlock::open("/dev/sdz1".into(), "Stick", &mut ctx);
            ex.raise(Dialog::Unlock(Box::new(u), crate::zipkey::Unlocks::Drive(None)));
        }
        10 => {
            ex.run(Command::SelectAll, &mut ctx);
            ex.begin_batch_rename(&mut ctx);
        }
        11 => drop(ex.open_connect(&mut ctx)),
        12 => {
            let step = reprisefs::netshare::mount::Step::Login(crate::shares::tests::login(false));
            steps.as_ref().expect("a connection").send(step).expect("send");
            ex.poll_connection(&mut ctx);
        }
        13 => {
            ex.take_up();
            ex.raise(Dialog::Question {
                title: "Connect to nas".into(),
                text: "Go on?".into(),
                choices: vec!["Yes".into(), "No".into()],
                about: crate::shares::Asking::Connection,
                focus: None,
            });
        }
        14 => drop(ex.open_add_favorite()),
        15 => drop(ex.open_organize()),
        16 => drop(ex.new_shortcut(&mut ctx)),
        17 => drop(ex.choose_details(&mut ctx)),
        18 => drop(ex.run(Command::SortPhotosHere, &mut ctx)),
        _ => return None,
    }
    ex.answered = false;
    assert!(ex.dialog().is_some(), "row {i} raises a box");
    Some(Raised { _dir: dir, ex, ctx, meter, kept, _steps: steps })
}

fn exit(mut r: Raised, ev: repriseapp::Event) -> Left {
    r.ex.event(crate::DIALOG, ev, &mut r.ctx);
    Left {
        up: (r.ex.children().into_iter()).find(|c| c.id == crate::DIALOG).map(|c| c.title),
        boxes: r.ex.dialogs.len(),
        undo: r.ex.undo,
        acting: r.ex.acting.len(),
        connection: r.ex.connection.is_some(),
        put: r.ex.put.is_some(),
        job_waits: r.meter.map(|m| m.asking()),
        kept: r.kept.map(|p| std::fs::read_to_string(p).unwrap_or_default()),
    }
}

#[test]
fn every_box_leaves_the_same_by_its_close_box_as_by_escape() {
    let mut rows = Vec::new();
    for i in 0.. {
        let Some(r) = raise(i) else {
            break;
        };
        assert_eq!(r.ex.dialog().and_then(row), Some(i), "row {i} raises its kind");
        let closed = exit(r, repriseapp::Event::CloseRequest);
        let escaped = exit(raise(i).expect("the row again"), key_event_escape());
        assert_eq!(closed, escaped, "row {i}");
        assert_eq!(closed.up, None, "row {i} leaves no box");
        rows.push(i);
    }
    assert_eq!(rows.len(), 19, "a row for every kind with a window");
}

/// The question of row `i` about `file`; `None` past the last row.
fn question(i: usize, file: PathBuf) -> Option<Asks> {
    Some(match i {
        0 => {
            let (path, plan) = erasing(file);
            Asks::Delete { paths: vec![path], plans: vec![plan] }
        }
        1 => {
            let dir = file.parent().expect("a folder").canonicalize().expect("its path");
            let mut bins = Bins::new(dir.join(".trash"), vec![dir]);
            bins.policy.global.max_percent = 0;
            let plans = vec![Plan::Trash(None)];
            Asks::TooBig(reprisefs::dialogops::measure_in(Some(&bins), vec![file], plans))
        }
        2 => Asks::InZip { zip: file, paths: vec!["x".into()], for_good: true },
        3 => Asks::Mount(file),
        _ => return None,
    })
}

#[test]
fn only_the_first_button_of_a_question_about_files_acts() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form};
    use reprisekit::textedit::keysym;
    let press = |i: usize| form::Event::Pressed(BUTTON_IDS[i]);
    let ways: [(&str, Option<Event>, form::Event); 5] = [
        ("its close box", Some(Event::CloseRequest), form::Event::None),
        ("Escape", Some(Event::Key(key_in(keysym::ESCAPE))), form::Event::None),
        ("Enter", None, form::Event::Default),
        ("the second button", None, press(1)),
        ("the first button", None, press(0)),
    ];
    for (way, ev, out) in &ways {
        for i in 0.. {
            let dir = tempfile::tempdir().expect("a temp dir");
            let file = dir.file("a.txt", "keep");
            let (mut ctx, mut ex) = folder_window(dir.path());
            let Some(asks) = question(i, file.clone()) else {
                break;
            };
            let icon = IconSlot::chrome(&mut ctx.icons, crate::dialogs::TRASH_ICON, 32);
            ex.raise(Dialog::Confirm(Confirm::asking("t".into(), "x".into(), icon, asks)));
            let win = ex.dialog_win();
            match ev.clone() {
                Some(ev) => ex.event(win, ev, &mut ctx),
                None => ex.dialog_outcome(*out, &mut ctx),
            };
            wake_until(&mut ex, &mut ctx, |ex| {
                ex.jobs_pending == 0 && ex.removing.is_none() && ex.extracting.is_none()
            });
            // No zip and no UDisks2 here, so these two end in a box saying why.
            let acted = !file.exists() || ex.dialog().is_some();
            assert_eq!(acted, *way == "the first button", "row {i}, {way}");
        }
    }
}
