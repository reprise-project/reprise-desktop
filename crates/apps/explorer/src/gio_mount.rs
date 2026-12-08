//! Explorer's [`mount::Start`]: one GLib thread, started on first use, runs
//! `g_file_mount_enclosing_volume` with a `GMountOperation` whose requests are posted as
//! [`Event`]s and answered through [`Operation::reply`]. The only module that touches GLib, so
//! only the programs' binary links it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use gio::glib;
use gio::prelude::*;
use reprisefs::netshare::mount::{Ask, Code, Event, Failure, Operation, Reply};

/// A mount under way on the GLib thread.
struct Mounting {
    replies: async_channel::Sender<Reply>,
    cancellable: gio::Cancellable,
}

impl Operation for Mounting {
    fn reply(&self, r: Reply) {
        let _ = self.replies.try_send(r);
    }

    fn cancel(&self) {
        self.reply(Reply::Abort);
        self.cancellable.cancel();
    }
}

/// The [`mount::Start`] Connect to Server mounts with.
///
/// [`mount::Start`]: reprisefs::netshare::mount::Start
pub(crate) fn start(
    uri: &str,
    post: Box<dyn Fn(Event) + Send>,
) -> Result<Arc<dyn Operation>, String> {
    let (replies, answers) = async_channel::unbounded();
    let cancellable = gio::Cancellable::new();
    let mounting = Mounting {
        replies,
        cancellable: cancellable.clone(),
    };
    let uri = uri.to_string();
    context()?.invoke(move || begin(&uri, post, answers, cancellable));
    Ok(Arc::new(mounting))
}

/// The GLib thread's context, which that thread owns and iterates for good.
fn context() -> Result<&'static glib::MainContext, String> {
    static CONTEXT: OnceLock<Result<glib::MainContext, String>> = OnceLock::new();
    CONTEXT
        .get_or_init(|| {
            let context = glib::MainContext::new();
            let owned = context.clone();
            let started = std::thread::Builder::new()
                .name("glib".into())
                .spawn(move || {
                    let ran = owned.with_thread_default(|| {
                        // gvfs mounts over this shared connection, which by default SIGTERMs the
                        // whole process when the session bus goes away. GIO keeps it only weakly, so
                        // the setting lasts while this thread holds it.
                        let bus =
                            gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
                        if let Some(bus) = &bus {
                            bus.set_exit_on_close(false);
                        }
                        glib::MainLoop::new(Some(&owned), false).run();
                        drop(bus);
                    });
                    if let Err(e) = ran {
                        log::warn!("the GLib thread could not own its context: {e}");
                    }
                });
            started.map(|_| context).map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The request the server waits on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Open {
    None,
    Password(gio::AskPasswordFlags),
    Question,
}

/// Runs on the GLib thread. The operation, its handlers and gvfs's object for it are freed
/// once the mount is done and the answers end.
fn begin(
    uri: &str,
    post: Box<dyn Fn(Event) + Send>,
    answers: async_channel::Receiver<Reply>,
    cancellable: gio::Cancellable,
) {
    let post: Rc<dyn Fn(Event)> = Rc::<dyn Fn(Event) + Send>::from(post);
    let op = gio::MountOperation::new();
    let open = wire(&op, post.clone(), cancellable.clone());
    let finished = answers.clone();
    gio::File::for_uri(uri).mount_enclosing_volume(
        gio::MountMountFlags::NONE,
        Some(&op),
        Some(&cancellable),
        move |r| {
            finished.close();
            post(Event::Done(r.map_err(|e| failure(&e))));
        },
    );
    glib::MainContext::ref_thread_default().spawn_local(serve(op, open, answers));
}

/// Posts `op`'s requests, or turns them down once `cancellable` is cancelled.
fn wire(
    op: &gio::MountOperation,
    post: Rc<dyn Fn(Event)>,
    cancellable: gio::Cancellable,
) -> Rc<Cell<Open>> {
    let open = Rc::new(Cell::new(Open::None));
    let (o, p, c) = (open.clone(), post.clone(), cancellable.clone());
    op.connect_ask_password(move |op, message, user, _domain, flags| {
        // Run-last: GMountOperation's own handler would queue an "unhandled" reply holding the
        // operation on the global default context, which nothing in Reprise iterates.
        op.stop_signal_emission_by_name("ask-password");
        if c.is_cancelled() {
            op.reply(gio::MountOperationResult::Aborted);
            return;
        }
        o.set(Open::Password(flags));
        p(Event::Password(Ask {
            message: message.to_string(),
            user: user.to_string(),
            needs_user: flags.contains(gio::AskPasswordFlags::NEED_USERNAME),
            guest: flags.contains(gio::AskPasswordFlags::ANONYMOUS_SUPPORTED),
        }));
    });
    let (o, p) = (open.clone(), post.clone());
    // gio-rs binds no `ask-question`: its choices are a C array.
    op.connect_local("ask-question", false, move |args| {
        let op = args.first()?.get::<gio::MountOperation>().ok()?;
        op.stop_signal_emission_by_name("ask-question");
        if cancellable.is_cancelled() {
            op.reply(gio::MountOperationResult::Aborted);
            return None;
        }
        let message = args.get(1).and_then(|v| v.get::<String>().ok());
        let choices = args.get(2).and_then(|v| v.get::<glib::StrV>().ok());
        o.set(Open::Question);
        p(Event::Question {
            message: message.unwrap_or_default(),
            choices: choices
                .map(|c| c.iter().map(|s| s.to_string()).collect())
                .unwrap_or_default(),
        });
        None
    });
    let o = open.clone();
    op.connect_aborted(move |_| {
        o.set(Open::None);
        post(Event::Aborted);
    });
    open
}

/// Answers `op`'s requests until the answers end, then turns down one still open.
async fn serve(
    op: gio::MountOperation,
    open: Rc<Cell<Open>>,
    answers: async_channel::Receiver<Reply>,
) {
    while let Ok(r) = answers.recv().await {
        answer(&op, open.replace(Open::None), r);
    }
    answer(&op, open.replace(Open::None), Reply::Abort);
}

/// Fills in `op`'s answer to the `open` request: only the fields it asks for, as given, so an
/// empty user or domain stays empty.
fn answer(op: &gio::MountOperation, open: Open, r: Reply) {
    use gio::AskPasswordFlags as F;
    use gio::MountOperationResult::{Aborted, Handled};
    let result = match (open, r) {
        (Open::None, _) => return,
        (Open::Password(f), Reply::Login(c)) => {
            op.set_anonymous(false);
            if f.contains(F::NEED_USERNAME) {
                op.set_username(Some(&c.user));
            }
            if f.contains(F::NEED_DOMAIN) {
                op.set_domain(Some(&c.domain));
            }
            if f.contains(F::NEED_PASSWORD) {
                op.set_password(Some(&c.password));
            }
            Handled
        }
        (Open::Password(f), Reply::Guest) if f.contains(F::ANONYMOUS_SUPPORTED) => {
            op.set_anonymous(true);
            Handled
        }
        (Open::Question, Reply::Choice(i)) => match i32::try_from(i) {
            Ok(i) => {
                op.set_choice(i);
                Handled
            }
            Err(_) => Aborted,
        },
        _ => Aborted,
    };
    op.reply(result);
}

fn failure(e: &glib::Error) -> Failure {
    Failure {
        code: code(e),
        message: e.message().to_string(),
    }
}

fn code(e: &glib::Error) -> Code {
    use gio::IOErrorEnum as E;
    if let Some(k) = e.kind::<E>() {
        return match k {
            E::Cancelled | E::FailedHandled => Code::Cancelled,
            E::AlreadyMounted => Code::AlreadyMounted,
            E::HostNotFound => Code::HostNotFound,
            E::ConnectionRefused => Code::Refused,
            E::TimedOut => Code::TimedOut,
            E::NetworkUnreachable | E::HostUnreachable => Code::Unreachable,
            E::PermissionDenied => Code::Denied,
            E::NotSupported => Code::NotSupported,
            _ => Code::Other,
        };
    }
    match e.kind::<gio::ResolverError>() {
        Some(gio::ResolverError::NotFound) => Code::HostNotFound,
        Some(gio::ResolverError::TemporaryFailure) => Code::TimedOut,
        _ => Code::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::mpsc;

    use gio::MountOperationResult as R;
    use reprisefs::netshare::mount::Credentials;
    use zeroize::Zeroizing;

    #[test]
    fn mount_errors_read_by_their_code() {
        use gio::IOErrorEnum as E;
        let of = |e: E| code(&glib::Error::new(e, "Fehlgeschlagen"));
        assert_eq!(of(E::HostNotFound), Code::HostNotFound);
        assert_eq!(of(E::ConnectionRefused), Code::Refused);
        assert_eq!(of(E::TimedOut), Code::TimedOut);
        assert_eq!(of(E::NetworkUnreachable), Code::Unreachable);
        assert_eq!(of(E::HostUnreachable), Code::Unreachable);
        assert_eq!(of(E::PermissionDenied), Code::Denied);
        assert_eq!(of(E::FailedHandled), Code::Cancelled);
        assert_eq!(of(E::Cancelled), Code::Cancelled);
        assert_eq!(of(E::AlreadyMounted), Code::AlreadyMounted);
        assert_eq!(of(E::NotSupported), Code::NotSupported);
        assert_eq!(of(E::Busy), Code::Other);
        assert_eq!(of(E::Failed), Code::Other);
        assert_eq!(of(E::InvalidArgument), Code::Other);
        let resolver = |e| code(&glib::Error::new(e, ""));
        assert_eq!(resolver(gio::ResolverError::NotFound), Code::HostNotFound);
        assert_eq!(
            resolver(gio::ResolverError::TemporaryFailure),
            Code::TimedOut
        );
        let f = failure(&glib::Error::new(E::Failed, "Verbindung fehlgeschlagen"));
        assert_eq!(
            f,
            Failure {
                code: Code::Other,
                message: "Verbindung fehlgeschlagen".into()
            }
        );
    }

    #[test]
    fn a_mount_on_the_glib_thread_posts_its_outcome() {
        let (tx, rx) = mpsc::channel();
        let started = start("file:///", Box::new(move |e| _ = tx.send(e)));
        assert!(started.is_ok());
        let done = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert!(
            matches!(done, Ok(Event::Done(Err(Failure { .. })))),
            "a local folder is not mountable: {done:?}"
        );
    }

    fn creds() -> Credentials {
        Credentials {
            user: "bob".into(),
            domain: "HOME".into(),
            password: Zeroizing::new("pw".into()),
            remember: false,
        }
    }

    /// An operation that records its replies.
    fn recorded() -> (gio::MountOperation, Rc<RefCell<Vec<R>>>) {
        let op = gio::MountOperation::new();
        let replies = Rc::new(RefCell::new(Vec::new()));
        let r = replies.clone();
        op.connect_reply(move |_, result| r.borrow_mut().push(result));
        (op, replies)
    }

    fn ask_password(op: &gio::MountOperation) {
        op.emit_by_name::<()>(
            "ask-password",
            &[
                &"Password required",
                &"alice",
                &"WORKGROUP",
                &gio::AskPasswordFlags::NEED_PASSWORD,
            ],
        );
    }

    #[test]
    fn a_request_queues_nothing_elsewhere_and_the_operation_is_freed_once_answered() {
        let context = glib::MainContext::new();
        let (weak, replies, posted) = context
            .with_thread_default(|| {
                context.block_on(async {
                    let (op, replies) = recorded();
                    let weak = op.downgrade();
                    let (tx, rx) = mpsc::channel();
                    let posting: Rc<dyn Fn(Event)> = Rc::new(move |e| _ = tx.send(e));
                    let open = wire(&op, posting, gio::Cancellable::new());
                    ask_password(&op);
                    assert!(
                        !glib::MainContext::default().pending(),
                        "GMountOperation's own handler queued nothing on the default context"
                    );
                    let (answer, answers) = async_channel::unbounded();
                    answer.try_send(Reply::Login(creds())).unwrap();
                    drop(answer);
                    serve(op, open, answers).await;
                    (weak, replies, rx.try_iter().count())
                })
            })
            .unwrap();
        assert!(weak.upgrade().is_none(), "the operation is freed");
        assert_eq!(*replies.borrow(), [R::Handled]);
        assert_eq!(posted, 1);
    }

    #[test]
    fn a_request_after_cancel_or_left_open_is_turned_down() {
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| {
                context.block_on(async {
                    let (op, replies) = recorded();
                    let (tx, rx) = mpsc::channel();
                    let cancellable = gio::Cancellable::new();
                    let posting: Rc<dyn Fn(Event)> = Rc::new(move |e| _ = tx.send(e));
                    let open = wire(&op, posting, cancellable.clone());
                    ask_password(&op);
                    let (answer, answers) = async_channel::unbounded::<Reply>();
                    drop(answer);
                    serve(op.clone(), open, answers).await;
                    assert_eq!(
                        *replies.borrow(),
                        [R::Aborted],
                        "left open when the answers end"
                    );
                    cancellable.cancel();
                    ask_password(&op);
                    assert_eq!(*replies.borrow(), [R::Aborted, R::Aborted]);
                    assert_eq!(rx.try_iter().count(), 1, "nothing posted after cancel");
                })
            })
            .unwrap();
    }

    #[test]
    fn an_answer_fills_in_only_what_the_request_asks_for() {
        use gio::AskPasswordFlags as F;
        let (op, replies) = recorded();
        answer(&op, Open::Password(F::NEED_PASSWORD), Reply::Login(creds()));
        assert_eq!(op.password().as_deref(), Some("pw"));
        assert_eq!((op.username(), op.domain()), (None, None));

        let all = F::NEED_USERNAME | F::NEED_DOMAIN | F::NEED_PASSWORD;
        answer(&op, Open::Password(all), Reply::Login(creds()));
        assert_eq!(op.username().as_deref(), Some("bob"));
        assert_eq!(op.domain().as_deref(), Some("HOME"));
        assert!(!op.is_anonymous());

        answer(&op, Open::Password(F::NEED_PASSWORD), Reply::Guest);
        assert!(!op.is_anonymous(), "no guest where the server offers none");
        let guest = F::NEED_PASSWORD | F::ANONYMOUS_SUPPORTED;
        answer(&op, Open::Password(guest), Reply::Guest);
        assert!(op.is_anonymous());

        answer(&op, Open::None, Reply::Abort);
        answer(&op, Open::Question, Reply::Choice(usize::MAX));
        answer(&op, Open::Question, Reply::Choice(1));
        assert_eq!(op.choice(), 1);
        answer(&op, Open::Question, Reply::Guest);
        assert_eq!(
            *replies.borrow(),
            [
                R::Handled,
                R::Handled,
                R::Aborted,
                R::Handled,
                R::Aborted,
                R::Handled,
                R::Aborted
            ],
            "no reply where no request is open"
        );
    }
}
