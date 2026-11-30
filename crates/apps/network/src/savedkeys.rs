//! Saved Network Keys, from the folder's tasks: each network whose keys reprise-netagent keeps in
//! this user's keyring, with its type, and Remove, which asks first ([`ask`]). The list comes
//! from the items' attributes; no secret is read.

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::raster::Rect;
use reprisekit::{kit_tr, tr};

use crate::nm::{KeptKey, KeptList, KeptWhat, KeysWhy, NetType};

const W: i32 = 380;
const MARGIN: i32 = 12;
const INTRO_H: i32 = 3 * LINE_H;
const LIST_Y: i32 = MARGIN + INTRO_H + 9;
const ROWS: usize = 8;
const LIST_H: i32 = ROWS as i32 * listbox::ROW_H + 4;
const BELOW_Y: i32 = LIST_Y + LIST_H + 8;
const NOTE_W: i32 = W - 2 * MARGIN - BUTTON_W - 8;
const NOTE_H: i32 = 3 * LINE_H;
const CLOSE_Y: i32 = BELOW_Y + NOTE_H + 16;
pub const CLIENT: (i32, i32) = (W, CLOSE_Y + BUTTON_H + MARGIN);

const LIST: &str = "keys";
const REMOVE: &str = "remove";
const NOTE: &str = "note";
const CLOSE: &str = "close";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// Remove on this row: ask first.
    Remove(KeptKey),
    Close,
}

pub struct SavedKeys {
    pub form: Form,
    pub client: (i32, i32),
    keys: Vec<KeptKey>,
    /// The keyring is being read, or a Remove runs.
    busy: bool,
}

fn type_name(kind: NetType, shared: bool) -> String {
    let kind = match kind {
        NetType::Wireless => "wireless",
        NetType::Wired => "wired",
        NetType::Vpn => "vpn",
        NetType::WireGuard => "wireguard",
        NetType::Mobile => "mobile",
        NetType::Dsl => "dsl",
        NetType::Bluetooth => "bluetooth",
        NetType::Other => "other",
    };
    let shared = if shared { "yes" } else { "no" };
    tr!("savedkeys-type", kind = kind, shared = shared)
}

/// The row's name.
fn shown(k: &KeptKey) -> String {
    match &k.name {
        Some(name) => name.clone(),
        None => tr!("savedkeys-gone"),
    }
}

/// Remove's question for `k`: what goes, and what the connection does without it.
pub fn ask(k: &KeptKey) -> String {
    let what = match k.what {
        KeptWhat::Key => "key",
        KeptWhat::Password => "password",
        KeptWhat::Pin => "pin",
        KeptWhat::PrivateKey => "private-key",
        KeptWhat::Mixed => "mixed",
    };
    match (&k.name, k.shared) {
        (None, _) => tr!("savedkeys-remove-ask-gone", what = what),
        (Some(name), true) => tr!(
            "savedkeys-remove-ask-shared",
            what = what,
            name = name.as_str()
        ),
        (Some(name), false) => tr!("savedkeys-remove-ask", what = what, name = name.as_str()),
    }
}

impl SavedKeys {
    /// The dialog reading the keyring, until [`SavedKeys::show`] hands it the list.
    pub fn new() -> SavedKeys {
        let list = Rect::new(MARGIN, LIST_Y, W - 2 * MARGIN, LIST_H);
        let items = vec![
            Item::lines(
                "intro",
                Rect::new(MARGIN, MARGIN, W - 2 * MARGIN, INTRO_H),
                &[&tr!("savedkeys-intro")],
            ),
            Item::new(
                LIST,
                list,
                Control::ListBox {
                    list: ListBox::default(),
                    icons: Vec::new(),
                },
            )
            .named(tr!("savedkeys-list")),
            Item::lines(NOTE, Rect::new(MARGIN, BELOW_Y, NOTE_W, NOTE_H), &[]),
            Item::button(
                REMOVE,
                Rect::new(W - MARGIN - BUTTON_W, BELOW_Y, BUTTON_W, BUTTON_H),
                &tr!("savedkeys-remove"),
                false,
                false,
            ),
            Item::button(
                CLOSE,
                Rect::new(W - MARGIN - BUTTON_W, CLOSE_Y, BUTTON_W, BUTTON_H),
                &kit_tr!("close"),
                true,
                true,
            ),
        ];
        let mut form = Form::new(items);
        let top = CLOSE_Y - form::BAND_ABOVE;
        form.band = Some(Rect::new(0, top, W, CLIENT.1 - top));
        let mut d = SavedKeys {
            form,
            client: CLIENT,
            keys: Vec::new(),
            busy: true,
        };
        d.set_note(&tr!("savedkeys-reading"));
        d.form.focus_id(CLOSE);
        d
    }

    pub fn window_title() -> String {
        tr!("savedkeys-title")
    }

    fn set_note(&mut self, text: &str) {
        if let Some(it) = self.form.item_mut(NOTE) {
            it.control = Control::Lines(vec![text.to_owned()]);
        }
    }

    fn picked(&self) -> Option<usize> {
        match self.form.item(LIST).map(|i| &i.control) {
            Some(Control::ListBox { list, .. }) => list.selected.filter(|&i| i < self.keys.len()),
            _ => None,
        }
    }

    /// The keyring's list, or why there is none, and why a Remove failed (empty when its password
    /// prompt was dismissed). The pick stays on its network, or else on its row.
    pub fn show(&mut self, list: Result<KeptList, KeysWhy>, why: Option<String>) {
        let was = self.picked();
        let was_uuid = was.map(|i| self.keys[i].uuid.clone());
        self.busy = false;
        let note = match &list {
            Ok(l) if l.partly_locked => tr!("savedkeys-partly-locked"),
            Ok(l) if l.keys.is_empty() => tr!("savedkeys-none"),
            Ok(_) => String::new(),
            Err(KeysWhy::NoKeyring) => tr!("savedkeys-no-keyring"),
            Err(KeysWhy::Locked) => tr!("savedkeys-locked"),
            Err(KeysWhy::Failed(why)) => tr!("savedkeys-failed", why = why.as_str()),
        };
        self.keys = list.map(|l| l.keys).unwrap_or_default();
        let n = self.keys.len();
        let pick = (was_uuid.and_then(|u| self.keys.iter().position(|k| k.uuid == u)))
            .or(was.map(|i| i.min(n.saturating_sub(1))))
            .filter(|_| n > 0);
        let rows = self.keys.iter().map(shown);
        if let Some(Control::ListBox { list, .. }) =
            self.form.item_mut(LIST).map(|i| &mut i.control)
        {
            *list = ListBox::new(rows.collect(), pick);
            list.detail = (self.keys.iter())
                .map(|k| type_name(k.kind, k.shared))
                .collect();
            if let Some(i) = pick {
                list.reveal(i, ROWS);
            }
        }
        match why.filter(|w| !w.is_empty()) {
            Some(why) => self.set_note(&why),
            None => self.set_note(&note),
        }
        self.sync_remove();
    }

    /// Remove was answered Yes: Remove greys until the keyring answers.
    pub fn removing(&mut self) {
        self.busy = true;
        self.set_note(&tr!("savedkeys-removing"));
        self.sync_remove();
    }

    /// Remove greys with no row picked and while the keyring is read; the keyboard it had goes to
    /// the list.
    fn sync_remove(&mut self) {
        let on = !self.busy && self.picked().is_some();
        let focused = self.form.focus() == self.form.index_of(REMOVE);
        self.form.set_enabled(REMOVE, on);
        if focused && !on {
            self.form.focus_id(LIST);
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed(LIST) => {
                self.sync_remove();
                Outcome::Redraw
            }
            form::Event::Pressed(REMOVE) => match self.picked().filter(|_| !self.busy) {
                Some(i) => Outcome::Remove(self.keys[i].clone()),
                None => Outcome::None,
            },
            form::Event::Pressed(CLOSE) | form::Event::Default | form::Event::Cancel => {
                Outcome::Close
            }
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(uuid: &str, name: Option<&str>, kind: NetType) -> KeptKey {
        KeptKey {
            uuid: uuid.into(),
            name: name.map(Into::into),
            kind,
            shared: false,
            what: KeptWhat::Key,
        }
    }

    fn keys() -> Vec<KeptKey> {
        vec![
            key("u-home", Some("Home"), NetType::Wireless),
            KeptKey {
                shared: true,
                what: KeptWhat::Password,
                ..key("u-vpn", Some("Office"), NetType::Vpn)
            },
            key("u-gone", None, NetType::Wireless),
        ]
    }

    fn listed() -> KeptList {
        KeptList {
            keys: keys(),
            partly_locked: false,
        }
    }

    fn list_of(keys: Vec<KeptKey>) -> KeptList {
        KeptList {
            keys,
            partly_locked: false,
        }
    }

    fn rows(d: &SavedKeys) -> Vec<String> {
        let Some(Control::ListBox { list, .. }) = d.form.item(LIST).map(|i| &i.control) else {
            panic!("the list is a list box");
        };
        (list.items.iter().zip(&list.detail))
            .map(|(name, kind)| format!("{name} | {kind}"))
            .collect()
    }

    fn note(d: &SavedKeys) -> String {
        match &d.form.item(NOTE).unwrap().control {
            Control::Lines(l) => l.join(" "),
            _ => panic!("the note is lines"),
        }
    }

    fn pick(d: &mut SavedKeys, i: usize) {
        if let Some(Control::ListBox { list, .. }) = d.form.item_mut(LIST).map(|i| &mut i.control) {
            list.selected = Some(i);
        }
        d.event(form::Event::Changed(LIST));
    }

    fn remove_lit(d: &SavedKeys) -> bool {
        matches!(
            d.form.item(REMOVE).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    #[test]
    fn the_dialog_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut locked = SavedKeys::new();
            locked.show(Err(KeysWhy::Locked), None);
            let mut failed = SavedKeys::new();
            failed.show(Ok(listed()), Some(tr!("savedkeys-not-removed").to_string()));
            vec![
                ("reading".into(), SavedKeys::new().form),
                ("locked".into(), locked.form),
                ("failed".into(), failed.form),
            ]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn each_network_is_a_row_with_its_type_and_remove_takes_the_picked_one() {
        let mut d = SavedKeys::new();
        assert_eq!(note(&d), "Reading your keyring...");
        d.show(Ok(listed()), None);
        assert_eq!(
            rows(&d),
            [
                "Home | Wireless",
                "Office | VPN, shared",
                "Removed connection | Wireless",
            ]
        );
        assert_eq!(note(&d), "");
        assert!(!remove_lit(&d), "nothing picked");
        assert_eq!(d.event(form::Event::Pressed(REMOVE)), Outcome::None);
        pick(&mut d, 1);
        assert!(remove_lit(&d));
        assert_eq!(
            d.event(form::Event::Pressed(REMOVE)),
            Outcome::Remove(keys()[1].clone())
        );
        assert!(
            remove_lit(&d),
            "nothing goes until the question is answered"
        );
        d.removing();
        assert_eq!(note(&d), "Removing the network's keys...");
        assert!(!remove_lit(&d), "greyed until the keyring answers");
        assert_eq!(d.event(form::Event::Pressed(REMOVE)), Outcome::None);
        let mut after = keys();
        after.remove(1);
        d.show(Ok(list_of(after)), None);
        assert_eq!(rows(&d).len(), 2);
        assert!(
            remove_lit(&d),
            "the pick moves to the row that took its place"
        );
    }

    #[test]
    fn the_pick_follows_its_network_when_the_list_changes() {
        let mut d = SavedKeys::new();
        d.show(Ok(listed()), None);
        pick(&mut d, 1);
        let mut more = keys();
        more.insert(0, key("u-attic", Some("Attic"), NetType::Wired));
        d.show(Ok(list_of(more)), None);
        assert_eq!(d.picked(), Some(2), "still Office");
    }

    #[test]
    fn a_locked_keyring_an_empty_one_and_a_failed_remove_say_so() {
        let mut d = SavedKeys::new();
        d.show(Err(KeysWhy::Locked), None);
        assert!(rows(&d).is_empty());
        assert_eq!(
            note(&d),
            "Your keyring is locked, so the keys it keeps can't be shown. Open Saved Network Keys \
             again in a moment to unlock it."
        );
        d.show(Ok(list_of(Vec::new())), None);
        assert_eq!(note(&d), "Your keyring keeps no network keys.");
        let partly = KeptList {
            partly_locked: true,
            ..listed()
        };
        d.show(Ok(partly), None);
        assert_eq!(rows(&d).len(), 3, "the unlocked keyring's keys are listed");
        assert_eq!(
            note(&d),
            "Some keys are in a keyring that stayed locked, so they aren't listed."
        );
        d.show(Ok(listed()), Some("Not authorized.".into()));
        assert_eq!(note(&d), "Not authorized.");
        d.show(Ok(listed()), Some(String::new()));
        assert_eq!(note(&d), "", "a dismissed password prompt says nothing");
    }

    #[test]
    fn remove_asks_naming_what_goes_and_whether_the_settings_stay() {
        let home = &keys()[0];
        assert_eq!(
            ask(home),
            "Remove the saved key of Home? It is asked for at every connect from now on."
        );
        assert_eq!(
            ask(&keys()[1]),
            "Remove your saved copy of the password of Office? The connection is shared with \
             other users, so its settings stay, and the next connect asks you for it."
        );
        let tunnel = KeptKey {
            what: KeptWhat::PrivateKey,
            ..key("u-wg", Some("Tunnel"), NetType::WireGuard)
        };
        assert_eq!(
            ask(&tunnel),
            "Remove the saved WireGuard private key of Tunnel? Unless you have a copy of it, the \
             connection can't be made until it gets a new key."
        );
        let gone = KeptKey {
            what: KeptWhat::PrivateKey,
            ..key("u-gone", None, NetType::WireGuard)
        };
        assert_eq!(
            ask(&gone),
            "Remove the saved WireGuard private key of a connection that no longer exists? \
             Unless you have a copy of it, it is gone for good."
        );
    }

    #[test]
    fn close_and_escape_close_the_dialog() {
        let mut d = SavedKeys::new();
        assert_eq!(d.event(form::Event::Pressed(CLOSE)), Outcome::Close);
        assert_eq!(d.event(form::Event::Cancel), Outcome::Close);
    }
}
