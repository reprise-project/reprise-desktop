//! `org.freedesktop.impl.portal.Background`: which apps run with and
//! without a window, and the "running in the background" prompt.

use reprisekit::controls::askingapp::AskingApp;
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, OwnedVariant};

const STATE_RUNNING: u32 = 1;

const RESULT_FORBID: u32 = 0;
const RESULT_ALLOW: u32 = 1;
const RESULT_ALLOW_ONCE: u32 = 2;

/// Where xdg-desktop-portal puts NotifyBackground's handles, unlike every other request's.
const NOTIFY_PREFIX: &str = "/org/freedesktop/portal/desktop/notify/";

/// How long after a change [`running`] is read again for RunningApplicationsChanged, so a window
/// swapped for another, or for a box, within it sends nothing.
const SETTLE: Duration = Duration::from_millis(500);

pub struct Background {
    pub frontend: crate::Frontend,
    pub link: crate::inputlink::Link,
    pub ask: Ask,
}

/// The background prompt, [`crate::permit::ask_with`] outside tests. Blocking.
pub type Ask = fn(
    crate::permit::Kind,
    crate::permit::Input,
    &std::sync::atomic::AtomicBool,
) -> crate::permit::Answer;

#[zbus::interface(name = "org.freedesktop.impl.portal.Background")]
impl Background {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }

    async fn get_app_state(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<HashMap<String, OwnedVariant>> {
        self.frontend.check(&hdr).await?;
        // An app left out reads as in the background, and xdg-desktop-portal kills a background app
        // the user forbade; an error skips the round.
        let running = running(&self.link, &self.frontend)
            .ok_or_else(|| zbus::fdo::Error::Failed("no list of sandboxed windows".into()))?;
        Ok(running.into_iter().map(|id| (id, OwnedVariant::from(STATE_RUNNING))).collect())
    }

    #[zbus(signal)]
    async fn running_applications_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    async fn notify_background(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        app_id: String,
        name: String,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        let asker = self.frontend.check(&hdr).await?;
        let id = app_id.clone();
        let ask = self.ask;
        let request = crate::Served::under(NOTIFY_PREFIX, server, &handle, &asker, &app_id).await?;
        let answer = request
            .run(None, move |cancel| {
                let app = if name.trim().is_empty() {
                    crate::remotedesktop::asking(&id)
                } else {
                    AskingApp { name, id: id.clone() }
                };
                let input = crate::permit::Input {
                    parent: None,
                    app_id: id,
                    app,
                    offer_remember: true,
                    ..Default::default()
                };
                ask(crate::permit::Kind::Background, input, &cancel)
            })
            .await;
        request.end().await;
        let result = background_result(answer);
        log::info!("NotifyBackground for {app_id:?}: {result}");
        Ok((crate::RESPONSE_OK, HashMap::from([("result".into(), result.into())])))
    }
}

/// The sandboxed apps with a window, and those that wait for the answer to a box of ours, which
/// may have hidden theirs for it. None before the compositor's first list.
fn running(link: &crate::inputlink::Link, frontend: &crate::Frontend) -> Option<BTreeSet<String>> {
    let mut apps = link.sandboxed()?;
    apps.extend(frontend.asking());
    Some(apps)
}

/// Send RunningApplicationsChanged each time [`running`] settles on a new set.
pub async fn announce(
    conn: zbus::Connection,
    link: crate::inputlink::Link,
    frontend: crate::Frontend,
) {
    let Ok(emitter) = SignalEmitter::new(&conn, crate::PATH) else {
        return;
    };
    let (windows, requests) = (link.sandboxed_changes(), frontend.changes());
    let mut emitted = running(&link, &frontend).unwrap_or_default();
    while futures_lite::future::or(windows.recv(), requests.recv()).await.is_ok() {
        async_io::Timer::after(SETTLE).await;
        while windows.try_recv().is_ok() || requests.try_recv().is_ok() {}
        if settled(&mut emitted, running(&link, &frontend).unwrap_or_default())
            && let Err(e) = Background::running_applications_changed(&emitter).await
        {
            log::warn!("RunningApplicationsChanged: {e}");
        }
    }
}

/// Whether `now` differs from the set last announced, taking it as the new `emitted` when it does.
fn settled(emitted: &mut BTreeSet<String>, now: BTreeSet<String>) -> bool {
    if *emitted == now {
        return false;
    }
    *emitted = now;
    true
}

/// The frontend's answer for the prompt: Allow with Remember allows for
/// good, Deny forbids, and Allow alone or no answer allows this run.
fn background_result(answer: crate::permit::Answer) -> u32 {
    use crate::permit::Answer;
    match answer {
        Answer::Allow { remember: true } => RESULT_ALLOW,
        Answer::Deny => RESULT_FORBID,
        Answer::Allow { remember: false } | Answer::Dismissed => RESULT_ALLOW_ONCE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::until_async;

    #[test]
    fn a_change_is_announced_once_and_a_set_back_where_it_was_not_at_all() {
        let set = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        let mut emitted = set(&["org.example.Chat"]);
        assert!(!settled(&mut emitted, set(&["org.example.Chat"])));
        assert!(settled(&mut emitted, set(&["org.example.Chat", "org.example.Sync"])));
        assert!(!settled(&mut emitted, set(&["org.example.Chat", "org.example.Sync"])));
        assert!(settled(&mut emitted, set(&[])));
        assert_eq!(emitted, set(&[]));
    }

    #[test]
    fn allow_with_remember_allows_for_good_and_no_answer_allows_once() {
        use crate::permit::Answer;
        assert_eq!(background_result(Answer::Allow { remember: true }), RESULT_ALLOW);
        assert_eq!(background_result(Answer::Allow { remember: false }), RESULT_ALLOW_ONCE);
        assert_eq!(background_result(Answer::Dismissed), RESULT_ALLOW_ONCE);
        assert_eq!(background_result(Answer::Deny), RESULT_FORBID);
    }

    #[test]
    fn a_listed_app_runs_and_a_missing_list_is_an_error_and_not_an_empty_answer() {
        use crate::inputlink::tests::{idle_link, link_listing};
        let bus = crate::lockmode::tests::bus();
        zbus::block_on(async {
            for (link, running) in
                [(idle_link(), None), (link_listing("org.example.Chat"), Some(1))]
            {
                let (client, portal) = crate::tests::portal_with(&bus, |frontend| Background {
                    frontend,
                    link,
                    ask: allow_for_good,
                })
                .await;
                let call =
                    crate::tests::call_portal(&client, &portal, "Background", "GetAppState", &());
                let answer = call.await;
                let Some(state) = running else {
                    assert!(matches!(answer, Err(zbus::Error::FDO(_))), "{answer:?}");
                    continue;
                };
                let states = answer.unwrap().body().deserialize::<crate::Results>().unwrap();
                assert_eq!(states.len(), 1);
                assert_eq!(u32::try_from(&states["org.example.Chat"]).ok(), Some(state));
            }
        });
    }

    const CHAT: &str = "org.example.Chat";
    const SHOT: &str = "org.example.Shot";

    /// A portal whose [`announce`] runs, with [`CHAT`] the one sandboxed app that has a window.
    async fn announcing(
        bus: &crate::lockmode::tests::Bus,
        ask: Ask,
    ) -> (zbus::Connection, zbus::Connection, crate::inputlink::Link, crate::Frontend) {
        let link = crate::inputlink::tests::link_listing(CHAT);
        let mut served = None;
        let (client, portal) = crate::tests::portal_with(bus, |frontend| {
            served = Some(frontend.clone());
            Background { frontend, link: link.clone(), ask }
        })
        .await;
        let frontend = served.unwrap();
        zruntime::spawn(announce(portal.clone(), link.clone(), frontend.clone())).detach();
        let requests = &frontend.requests;
        until_async("the listener", || requests.lock().unwrap().changed.is_some()).await;
        (client, portal, link, frontend)
    }

    async fn apps_running(client: &zbus::Connection, portal: &zbus::Connection) -> Vec<String> {
        let answer = crate::tests::call_portal(client, portal, "Background", "GetAppState", &());
        let body = answer.await.unwrap().body();
        let mut apps: Vec<_> = body.deserialize::<crate::Results>().unwrap().into_keys().collect();
        apps.sort();
        apps
    }

    #[test]
    fn an_app_runs_while_a_box_is_up_for_it_and_both_ends_of_that_are_announced() {
        use futures_lite::StreamExt;
        let bus = crate::lockmode::tests::bus();
        zbus::block_on(async {
            let (client, portal, _link, frontend) = announcing(&bus, allow_for_good).await;
            let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal);
            let rule = rule.member("RunningApplicationsChanged").build().unwrap();
            let mut signals =
                zbus::MessageStream::for_match_rule(rule, &client, None).await.unwrap();
            let announced = async |signals: &mut zbus::MessageStream| {
                let signal = reprisebus::or_late(reprisebus::testbus::CEILING, signals.next());
                signal.await.flatten().expect("a signal").unwrap();
            };
            let name = client.unique_name().unwrap().to_string();
            let asker = crate::Caller { frontend, name };
            let held = asker.hold(&Default::default(), SHOT, true, &[], true).unwrap();
            announced(&mut signals).await;
            assert_eq!(apps_running(&client, &portal).await, [CHAT, SHOT]);
            drop(held);
            announced(&mut signals).await;
            assert_eq!(apps_running(&client, &portal).await, [CHAT]);
        });
    }

    fn allow_for_good(
        _: crate::permit::Kind,
        _: crate::permit::Input,
        _: &std::sync::atomic::AtomicBool,
    ) -> crate::permit::Answer {
        crate::permit::Answer::Allow { remember: true }
    }

    #[test]
    fn notify_background_takes_the_notify_handle() {
        let bus = crate::lockmode::tests::bus();
        zbus::block_on(async {
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| Background {
                frontend,
                link: crate::inputlink::tests::idle_link(),
                ask: allow_for_good,
            })
            .await;
            let handle = format!("{NOTIFY_PREFIX}background0");
            let path = ObjectPath::try_from(handle.as_str()).unwrap();
            let body = (path, "org.example.App", "Example");
            let reply = crate::tests::call_portal(
                &client,
                &portal,
                "Background",
                "NotifyBackground",
                &body,
            );
            let reply = reply.await.expect("the notify handle is taken");
            let (code, results) = reply.body().deserialize::<(u32, crate::Results)>().unwrap();
            assert_eq!(code, crate::RESPONSE_OK);
            let result = results.get("result").map(|v| u32::try_from(v).unwrap());
            assert_eq!(result, Some(RESULT_ALLOW));
            assert!(!crate::tests::request_served(&portal, &handle).await);
        });
    }
}
