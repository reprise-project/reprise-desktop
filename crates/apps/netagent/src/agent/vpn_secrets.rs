//! A `GetSecrets` for a VPN's `vpn` setting. The secrets `vpn.data`'s flags leave to the agent
//! come from the keyring first, which answers alone when it holds each of them and none is
//! never saved. Otherwise a request that may box runs the plugin's auth dialog in its external UI
//! mode with the profile and the secrets known so far, and boxes the rows it asks; a dialog
//! without that mode asks in its own window ([`super::vpn_window`]). The routing
//! and the session's state are decided before the dialog runs, so a request handed on never
//! starts it. The agent-owned secrets typed in the box or the window are stored after it.
//! NetworkManager never sets REQUEST_NEW for a VPN, so an interactive request within the window of
//! a secret's answer ([`Answered`]) that the plugin's hints may name, or one whose hints name a
//! secret NetworkManager sent with the request, is its refusal ([`vpn::refused`]); a dynamic
//! challenge never is. The refused value goes neither to the dialog nor back, the dialog runs
//! with `-r`, the box says it was not accepted, and a request that may not box gets NoSecrets.

use super::vpn_window::Window;
use super::*;
use crate::vpn::dialog::{self, Failed};
use crate::vpn::oldstyle;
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
        let (profile, network) = (
            super::profile_id(&settings).to_owned(),
            super::network_name(&settings),
        );
        let service = settings.text(SETTING, "service-type").to_owned();
        let bound = keyring::binding(&settings, self.owns(&settings));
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
        let sent = settings.map(SETTING, "secrets").unwrap_or(&none);
        let given: Vec<String> = (sent.iter())
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        let refused = vpn::refused(&kept, &given, hints, flags, |k| {
            (self.answered).repeated(&uuid, &Slot::new(SETTING, k), start)
        });
        let renew = flags & rules::REQUEST_NEW != 0 || !refused.is_empty();
        if renew {
            log::info!("{uuid} {SETTING}: asked again, so refused");
        }
        let profile_path = key.path.clone();
        // Notes the answer for the kept secrets and those typed in the box or given by the window.
        let note = |typed: &[String]| {
            let now = Instant::now();
            let mut answered = slots.clone();
            for k in typed {
                let slot = Slot::new(SETTING, k);
                if !answered.contains(&slot) {
                    answered.push(slot);
                }
            }
            (answered.iter()).for_each(|slot| self.answered.note(&uuid, slot, now, window));
            self.clear_on_activated(&uuid, &profile_path, answered);
        };
        let mut stored = VpnSecrets::default();
        // The refused values NetworkManager sent or the keyring holds, which a window may give
        // back.
        let mut stale = VpnSecrets::default();
        for (k, v) in sent.iter().filter(|(k, _)| refused.contains(k)) {
            stale.set(k, v.clone());
        }
        if !kept.is_empty() {
            let (may, expects) = {
                let e = lock(&self.expected);
                (e.may_prompt(&uuid, start), e.expects(&uuid, start))
            };
            let unlock = interactive && may && (expects || !self.expected_elsewhere(&uuid).await);
            if !self.after_writes(&uuid, &watch, end).await {
                return Err(withdrawn());
            }
            let due = (Instant::now() + LOOKUP_MAX).min(end);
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
            let ids = (uuid.as_str(), bound.as_slice());
            let found = keyring::lookup(&self.session, ids, &slots, stop, due).await;
            for (k, v) in kept.iter().zip(found.values) {
                // A refused secret goes neither to the dialog nor back to NetworkManager.
                match v {
                    Some(v) if refused.contains(k) => stale.set(k, v),
                    Some(v) => stored.set(k, v),
                    None => {}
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
                note(&[]);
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
            let refuse = stored.is_empty() || renew;
            // A click on the balloon runs the dialog, so a plugin without one gets none.
            if refuse
                && balloon::wanted(r, flags, lock(&self.expected).facts)
                && (self.plugins.find(&service)).is_some_and(|p| p.auth_dialog.is_some())
            {
                let shown = (crate::vpnbox::ICON_NAME, remember::PASSWORD);
                self.offer_balloon(r, flags, &key, &uuid, &network, shown);
            }
            return match refuse {
                true => Err(r.into()),
                false => Ok(stored),
            };
        }
        let program = self.plugins.find(&service).and_then(|p| {
            if p.auth_dialog.is_none() {
                log::info!("{}: no auth dialog", p.file.display());
            }
            p.auth_dialog.map(|d| (d, p.external_ui, p.hints))
        });
        let Some((program, external, takes_hints)) = program else {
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
        for (k, v) in sent.iter().filter(|(k, _)| !refused.contains(k)) {
            known.set(k, v.clone());
        }
        for (k, v) in &stored.0 {
            known.set(k, v.clone());
        }
        let input = dialog::input(
            data.iter().map(|(k, v)| (k.as_str(), v.as_str())),
            known.0.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        );
        let handed: Vec<String> = (known.0.iter())
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        drop(known);
        let request = dialog::Request {
            uuid: &uuid,
            id: &id,
            service: &service,
            interactive: true,
            renew,
            hints,
        };
        if !external {
            drop(settings);
            let window = Window {
                program: &program,
                argv: oldstyle::argv(&request, takes_hints),
                input,
                uuid: &uuid,
                network: &network,
                expected,
                end,
            };
            let mut secrets = self.vpn_window(&watch, window).await?;
            // The window has no row to blank: what the user typed differs from the refused value.
            (secrets.0).retain(|(k, v)| (stale.0.iter()).all(|(sk, sv)| sk != k || sv != v));
            drop(stale);
            if !refused.is_empty() && !(secrets.0.iter()).any(|(k, _)| refused.contains(k)) {
                return Err(Error::NoSecrets(
                    "the plugin's window gives nothing new for a refused secret".into(),
                ));
            }
            note(
                &(secrets.0.iter())
                    .map(|(k, _)| k.clone())
                    .collect::<Vec<_>>(),
            );
            let ids = (
                uuid.as_str(),
                profile.as_str(),
                service.as_str(),
                key.path.as_str(),
            );
            let asked = need::Asked::Vpn(vpn::Asked::default());
            (self.store_kept(hdr, &watch, (ids, &bound), &kept, &secrets, asked)).await;
            return Ok(secrets);
        }
        drop(stale);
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
        // What a dialog gives for a refused secret, or for a kept one the agent did not hand it,
        // is dropped, whatever its source; the box asks for a kept one the dialog gave as found.
        let unhanded = |k: &String| kept.contains(k) && !handed.contains(k);
        let withheld = |k: &String| refused.contains(k) || unhanded(k);
        for row in answer.found.drain(..) {
            if unhanded(&row.key)
                && !refused.contains(&row.key)
                && answer.asked.rows.len() < vpn::ROWS_MAX
            {
                answer.asked.rows.push(row);
            }
        }
        answer.given.0.retain(|(k, _)| !withheld(k));
        for row in &mut answer.asked.rows {
            if withheld(&row.key) {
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
            note(&[]);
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
            identity: String::new(),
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
        let (values, _) = self
            .typed(
                id,
                wait,
                end,
                (&network, crate::wifi::icon_name(false), remember::PASSWORD),
            )
            .await?;
        if values.len() != keys.len() {
            return Err(Error::Failed("the box answered another set of keys".into()));
        }
        note(&keys);
        let typed = VpnSecrets(keys.into_iter().zip(values).collect());
        let ids = (
            uuid.as_str(),
            profile.as_str(),
            service.as_str(),
            path.as_str(),
        );
        (self.store_kept(hdr, &watch, (ids, &bound), &kept, &typed, asked)).await;
        for (k, v) in typed.0 {
            reply.set(&k, v);
        }
        Ok(reply)
    }

    /// Stores the agent-owned (`kept`) ones of the secrets typed for the profile at `path` once
    /// its activation is up ([`Agent::remember_later`]).
    async fn store_kept(
        &self,
        hdr: &Header<'_>,
        watch: &Watch,
        ((uuid, id, service, path), bound): ((&str, &str, &str, &str), &[keyring::Attribute]),
        kept: &[String],
        typed: &VpnSecrets,
        asked: need::Asked,
    ) {
        let stores: Vec<(usize, Zeroizing<String>)> = (typed.0.iter().enumerate())
            .filter(|(_, (k, _))| kept.contains(k))
            .map(|(i, (_, v))| (i, v.clone()))
            .collect();
        let typed = Typed {
            uuid,
            id,
            bound,
            service,
            path,
            slots: (typed.0.iter())
                .map(|(k, _)| Slot::new(SETTING, k))
                .collect(),
            asked,
            flags: (typed.0.iter())
                .map(|(k, _)| match kept.contains(k) {
                    true => rules::AGENT_OWNED,
                    false => 0,
                })
                .collect(),
            unproven: false,
        };
        self.remember_later(hdr, watch, typed, stores, None).await;
    }
}
