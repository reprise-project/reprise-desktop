//! A `GetSecrets` for a VPN's `vpn` setting. The secrets `vpn.data`'s flags leave to the agent
//! come from the keyring first, which answers alone when it holds each of them and none is
//! never saved. Otherwise a request that may box runs the plugin's auth dialog in its external UI
//! mode with the profile and the secrets known so far, and boxes the rows it asks. The routing
//! and the session's state are decided before the dialog runs, so a request handed on never
//! starts it. The agent-owned secrets typed in the box are stored after it. NetworkManager never
//! sets REQUEST_NEW for a VPN, so an interactive request within the window of a kept secret's
//! answer ([`Answered`]) that the plugin's hints may name ([`vpn::refusable`]) is its refusal:
//! the refused value goes neither to the dialog nor back, the dialog runs with `-r`, and a request
//! that may not box gets NoSecrets.

use super::*;
use crate::vpn::dialog::{self, Failed};
use crate::vpn::{SETTING, Secrets as VpnSecrets};

impl Agent {
    pub(super) async fn vpn(
        &self,
        hdr: &Header<'_>,
        settings: dict::Settings,
        key: Key,
        flags: u32,
        hints: &[String],
    ) -> Result<VpnSecrets, Error> {
        let uuid = settings.text("connection", "uuid").to_owned();
        if uuid.is_empty() {
            return Err(Error::InvalidConnection("the profile has no uuid".into()));
        }
        let id = settings.text("connection", "id").to_owned();
        let network = if id.is_empty() {
            uuid.clone()
        } else {
            id.clone()
        };
        let service = settings.text(SETTING, "service-type").to_owned();
        let none = HashMap::new();
        let data = settings.map(SETTING, "data").unwrap_or(&none);
        let kept = vpn::kept(data);
        let window = answered::vpn_window(&settings);
        let start = Instant::now();
        let end = start + DEADLINE;
        let watch = self
            .owner
            .watch(hdr, Some(key.clone()))
            .ok_or_else(withdrawn)?;
        let slots: Vec<Slot> = kept.iter().map(|k| Slot::new(SETTING, k)).collect();
        // Unlike other settings, every answer is noted and every request that may interact
        // counts repeats: an autoconnect's re-ask would otherwise replay a refused password until
        // the connect times out. Each refusable slot is read, so a repeat counts once.
        let interactive = model::interactive(flags).is_ok();
        let refused: Vec<String> = if flags & rules::REQUEST_NEW != 0 {
            kept.clone()
        } else if flags & rules::ALLOW_INTERACTION != 0 {
            (vpn::refusable(&kept, hints).into_iter())
                .filter(|k| (self.answered).repeated(&uuid, &Slot::new(SETTING, k), start))
                .map(str::to_owned)
                .collect()
        } else {
            Vec::new()
        };
        let renew = flags & rules::REQUEST_NEW != 0 || !refused.is_empty();
        if renew {
            log::info!("{uuid} {SETTING}: asked again, so refused");
        }
        let note = || {
            let now = Instant::now();
            (slots.iter()).for_each(|slot| self.answered.note(&uuid, slot, now, window));
        };
        let mut stored = VpnSecrets::default();
        if !kept.is_empty() {
            let (may, expects) = {
                let e = lock(&self.expected);
                (e.may_prompt(&uuid, start), e.expects(&uuid, start))
            };
            let unlock = interactive && may && (expects || !self.expected_elsewhere(&uuid).await);
            let due = start + LOOKUP_MAX;
            let prompt_end = due - secrets::CALL;
            let stop: Until<'_> = pin!(async {
                let deadline = async {
                    async_io::Timer::at(prompt_end).await;
                };
                let lost = lost(&self.expected, |e, now| e.may_prompt(&uuid, now));
                futures_lite::future::or(watch.ended(), futures_lite::future::or(deadline, lost))
                    .await;
            });
            let stop = unlock.then_some(stop);
            let found = keyring::lookup(&self.session, &uuid, &slots, stop, due).await;
            for (k, v) in kept.iter().zip(found.values) {
                // A refused secret goes neither to the dialog nor back to NetworkManager.
                if let Some(v) = v.filter(|_| !refused.contains(k)) {
                    stored.set(k, v);
                }
            }
            if !watch.live() {
                return Err(withdrawn());
            }
            // A secret the hints name beyond the kept ones (a challenge) needs the dialog.
            let more = vpn::named(hints)
                .iter()
                .any(|n| !kept.iter().any(|k| k == n));
            if stored.0.len() == kept.len() && !vpn::never_saved(data) && !renew && !more {
                log::info!("{uuid} {SETTING}: from the keyring");
                note();
                return Ok(stored);
            }
            if unlock
                && (lock(&self.expected).facts)
                    .is_some_and(|f| f.allow(true) == Err(Refusal::Locked))
            {
                return Err(Error::UserCanceled(
                    "the screen locked during the keyring's prompt".into(),
                ));
            }
        }
        if let Err(r) = model::interactive(flags) {
            return match stored.is_empty() || renew {
                true => Err(r.into()),
                false => Ok(stored),
            };
        }
        let program = self.plugins.find(&service).and_then(|p| {
            let program = p.auth_dialog.filter(|_| p.external_ui);
            if program.is_none() {
                log::info!(
                    "{}: no auth dialog in the external UI mode",
                    p.file.display()
                );
            }
            program.map(|d| (d, p.hints))
        });
        let Some((program, takes_hints)) = program else {
            log::info!("{uuid} {SETTING}: no auth dialog this agent can run for {service:?}");
            return Err(Refusal::NothingAsked.into());
        };
        let expected = lock(&self.expected).request(&uuid, Instant::now());
        if !expected && self.expected_elsewhere(&uuid).await {
            // NetworkManager replaced any older request for the key with this one.
            self.owner
                .post(hdr, &self.poster, Some(&watch), Msg::Cancel(key))?;
            return Err(Refusal::ExpectedElsewhere.into());
        }
        let facts = lock(&self.expected).facts;
        facts.ok_or(Refusal::NoSession)?.allow(expected)?;
        let mut known = VpnSecrets::default();
        for (k, v) in settings.map(SETTING, "secrets").into_iter().flatten() {
            known.set(k, v.clone());
        }
        for (k, v) in &stored.0 {
            known.set(k, v.clone());
        }
        let input = dialog::input(
            data.iter().map(|(k, v)| (k.as_str(), v.as_str())),
            known.0.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        );
        drop(known);
        let request = dialog::Request {
            uuid: &uuid,
            id: &id,
            service: &service,
            interactive: true,
            renew,
            hints,
        };
        let argv = dialog::argv(&request, takes_hints);
        let env = dialog::env(std::env::vars_os());
        drop(settings);
        let out = dialog::run(&program, &argv, &env, &input, watch.ended()).await;
        drop(input);
        let out = match out {
            Ok(out) => out,
            Err(Failed::Stopped) => return Err(withdrawn()),
            Err(e) => {
                log::warn!("{uuid} {SETTING}: {}: {e}", program.path.display());
                return Err(Error::Failed(format!("the auth dialog failed: {e}")));
            }
        };
        let mut answer = vpn::read(&out).map_err(|e| {
            log::warn!("{uuid} {SETTING}: {}: {e}", program.path.display());
            Error::Failed(format!("the auth dialog's answer is unreadable: {e}"))
        })?;
        drop(out);
        // A dialog may read the keyring itself: what it says of a refused secret is dropped too.
        answer.given.0.retain(|(k, _)| !refused.contains(k));
        for row in &mut answer.asked.rows {
            if refused.contains(&row.key) {
                row.value = Zeroizing::default();
            }
        }
        let mut reply = stored;
        for (k, v) in answer.given.0 {
            reply.set(&k, v);
        }
        if answer.asked.rows.is_empty() {
            if renew {
                return Err(Error::NoSecrets(
                    "the auth dialog asks nothing for a refused secret".into(),
                ));
            }
            log::info!("{uuid} {SETTING}: the auth dialog asks nothing");
            note();
            return Ok(reply);
        }
        let asked = need::Asked::Vpn(answer.asked);
        let keys = asked.keys();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (done, wait) = async_channel::bounded(1);
        let ask = Ask {
            id,
            key,
            expected,
            uuid: uuid.clone(),
            network: network.clone(),
            asked: asked.clone(),
            again: renew,
            wps: false,
            wired: false,
            at: Instant::now(),
            remember: remember::Row::default(),
        };
        let path = ask.key.path.clone();
        self.owner
            .post(hdr, &self.poster, Some(&watch), Msg::Get { ask, done })?;
        let (values, _) = self.typed(id, wait, end, (&network, false)).await?;
        if values.len() != keys.len() {
            return Err(Error::Failed("the box answered another set of keys".into()));
        }
        note();
        let stores: Vec<(usize, Zeroizing<String>)> = (keys.iter().zip(&values).enumerate())
            .filter(|(_, (k, _))| kept.contains(k))
            .map(|(i, (_, v))| (i, v.clone()))
            .collect();
        // A cancel that comes after this can't be told from one after the reply.
        if !stores.is_empty() && watch.live() {
            let typed = Typed {
                uuid: &uuid,
                network: &network,
                service: &service,
                path: &path,
                slots: keys.iter().map(|k| Slot::new(SETTING, k)).collect(),
                asked,
            };
            self.remember_later(hdr, typed, stores, None);
        }
        for (k, v) in keys.iter().zip(values) {
            reply.set(k, v);
        }
        Ok(reply)
    }
}
