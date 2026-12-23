//! The keyboard: key tips level by level, and the focus walking the ribbon's buttons.

use super::{Action, Kind, Layout, Piece, Ribbon, Target, Tips};
use crate::controls::menu::{MenuCtx, MenuKey};
use crate::textedit::keysym;

/// A key the ribbon takes while [`Ribbon::active`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A letter or digit toward a key tip; Space presses the focused button.
    Char(char),
    Left,
    Right,
    Up,
    Down,
    /// Tab and Shift+Tab.
    Next,
    Prev,
    Enter,
    Escape,
}

impl Key {
    /// The key keysym `sym` typing `utf8` is, Shift held or not: arrows, Tab and Shift+Tab,
    /// Enter, Escape, and a letter, digit or Space.
    pub fn from_keysym(sym: u32, utf8: Option<&str>, shift: bool) -> Option<Key> {
        Some(match sym {
            keysym::LEFT | keysym::KP_LEFT => Key::Left,
            keysym::RIGHT | keysym::KP_RIGHT => Key::Right,
            keysym::UP | keysym::KP_UP => Key::Up,
            keysym::DOWN | keysym::KP_DOWN => Key::Down,
            keysym::TAB if shift => Key::Prev,
            keysym::TAB => Key::Next,
            keysym::ISO_LEFT_TAB => Key::Prev,
            keysym::RETURN | keysym::KP_ENTER => Key::Enter,
            keysym::ESCAPE => Key::Escape,
            _ => Key::Char(
                utf8.and_then(|s| s.chars().next())
                    .filter(|c| c.is_alphanumeric() || *c == ' ')?,
            ),
        })
    }
}

impl Ribbon {
    /// Alt or F10: the top key tips show, or the ribbon lets go of the keyboard.
    pub fn alt(&mut self) -> Action {
        if self.active() {
            self.close();
        } else {
            self.tips = Tips::Top;
        }
        Action::Redraw
    }

    /// The key tips showing at the current level, each with the part it presses.
    pub fn badges(&self, l: &Layout) -> Vec<(Target, &str)> {
        let mut out: Vec<(Target, &str)> = Vec::new();
        let tab = self.tabs.get(self.current);
        match self.tips {
            Tips::Off => {}
            Tips::Top => {
                out.push((Target::App, self.app_tip.as_str()));
                for (i, c) in self.quick.iter().enumerate() {
                    out.push((Target::Quick(i), c.tip.as_str()));
                }
                for (i, t) in self.tabs.iter().enumerate() {
                    out.push((Target::Tab(i), t.tip.as_str()));
                }
            }
            Tips::Tab | Tips::Drawer => {
                let Some(tab) = tab else { return out };
                let shown: Vec<(usize, bool)> = match (&self.drawer, self.tips) {
                    (Some(d), Tips::Drawer) => d.groups.iter().map(|(g, _)| (*g, false)).collect(),
                    _ => l
                        .groups
                        .iter()
                        .enumerate()
                        .map(|(g, gl)| (g, gl.folded))
                        .collect(),
                };
                for (g, folded) in shown {
                    let group = &tab.groups[g];
                    if folded {
                        out.push((Target::Group(g), group.tip.as_str()));
                        continue;
                    }
                    for (i, c) in group.commands.iter().enumerate() {
                        if !matches!(c.kind, Kind::Swatches { .. }) {
                            out.push((Target::command(g, i), c.tip.as_str()));
                        }
                    }
                }
            }
        }
        out.retain(|(_, tip)| !tip.is_empty());
        out
    }

    /// Whether `t`'s badge shows: its tip starts with what was typed.
    pub fn badge_shown(&self, tip: &str) -> bool {
        tip.to_uppercase().starts_with(&self.typed)
    }

    pub fn key(&mut self, l: &Layout, k: Key, cx: &MenuCtx) -> Action {
        if self.menu.is_some() {
            return self.menu_key(k, cx);
        }
        if self.tips != Tips::Off {
            return self.tip_key(l, k, cx);
        }
        if self.focus.is_some() {
            return self.focus_key(l, k, cx);
        }
        if k == Key::Escape && self.drawer.take().is_some() {
            self.pressed = None;
            return Action::Redraw;
        }
        Action::None
    }

    fn menu_key(&mut self, k: Key, cx: &MenuCtx) -> Action {
        let mk = match k {
            Key::Up => MenuKey::Up,
            Key::Down => MenuKey::Down,
            Key::Left => MenuKey::Left,
            Key::Right => MenuKey::Right,
            Key::Enter | Key::Char(' ') => MenuKey::Enter,
            Key::Escape => MenuKey::Escape,
            Key::Char(c) => MenuKey::Char(c),
            Key::Next | Key::Prev => return Action::Redraw,
        };
        let Some(m) = &mut self.menu else {
            return Action::None;
        };
        let from = m.by_key.then_some(m.from);
        let act = m.chain.key(&m.tree, mk, cx);
        let out = self.menu_acted(act);
        if self.menu.is_none() && out == Action::Redraw {
            self.focus = from;
        }
        match out {
            Action::None => Action::Redraw,
            out => out,
        }
    }

    fn tip_key(&mut self, l: &Layout, k: Key, cx: &MenuCtx) -> Action {
        match k {
            Key::Char(c) if !c.is_whitespace() => self.type_tip(l, c, cx),
            Key::Escape => {
                self.typed.clear();
                self.tips = match self.tips {
                    Tips::Drawer => {
                        let whole = self.drawer.take().is_some_and(|d| d.group.is_none());
                        self.pressed = None;
                        if whole { Tips::Top } else { Tips::Tab }
                    }
                    Tips::Tab => Tips::Top,
                    _ => Tips::Off,
                };
                Action::Redraw
            }
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Next | Key::Prev => {
                let first = match self.tips {
                    Tips::Top => Some(Target::Tab(self.current)),
                    _ => self.stops(l).into_iter().find(|t| !self.top_row(*t)),
                };
                self.tips = Tips::Off;
                self.typed.clear();
                self.focus = first.or(Some(Target::Tab(self.current)));
                Action::Redraw
            }
            _ => Action::Redraw,
        }
    }

    fn type_tip(&mut self, l: &Layout, c: char, cx: &MenuCtx) -> Action {
        self.typed.extend(c.to_uppercase());
        let typed = self.typed.clone();
        let badges = self.badges(l);
        let hit = badges
            .iter()
            .find(|(_, t)| t.to_uppercase() == typed)
            .map(|b| b.0);
        let any = badges.iter().any(|(_, t)| self.badge_shown(t));
        let Some(t) = hit else {
            if !any {
                self.typed.pop();
            }
            return Action::Redraw;
        };
        self.typed.clear();
        match t {
            Target::Tab(i) => {
                self.current = i;
                self.drawer = None;
                self.tips = Tips::Tab;
                if l.panel.is_none() {
                    self.open_drawer(l, None, cx);
                    self.tips = Tips::Drawer;
                }
                Action::Redraw
            }
            Target::Group(g) => {
                self.open_drawer(l, Some(g), cx);
                self.tips = Tips::Drawer;
                Action::Redraw
            }
            t => {
                if self.target_command(t).is_some_and(|c| !c.live(t.piece())) {
                    return Action::Redraw;
                }
                self.tips = Tips::Off;
                self.activate(l, t, true, cx)
            }
        }
    }

    fn top_row(&self, t: Target) -> bool {
        matches!(t, Target::App | Target::Quick(_) | Target::Tab(_))
    }

    /// The buttons the focus walks, in order: in the open drawer only, else the top rows and the
    /// current tab's groups.
    pub fn stops(&self, l: &Layout) -> Vec<Target> {
        let mut out = Vec::new();
        let tab = self.tabs.get(self.current);
        let group_stops = |g: usize, folded: bool, out: &mut Vec<Target>| {
            if folded {
                out.push(Target::Group(g));
                return;
            }
            let Some(group) = tab.and_then(|t| t.groups.get(g)) else {
                return;
            };
            for (i, c) in group.commands.iter().enumerate() {
                if !c.enabled {
                    continue;
                }
                match &c.kind {
                    Kind::Swatches { colors, .. } => {
                        out.extend((0..colors.len()).map(|k| Target::Command {
                            group: g,
                            command: i,
                            piece: Piece::Swatch(k),
                        }))
                    }
                    Kind::Split(_) if !c.main => out.push(Target::Command {
                        group: g,
                        command: i,
                        piece: Piece::Drop,
                    }),
                    _ => out.push(Target::command(g, i)),
                }
            }
        };
        if let Some(d) = &self.drawer {
            for (g, _) in &d.groups {
                group_stops(*g, false, &mut out);
            }
            return out;
        }
        out.push(Target::App);
        out.extend(
            (0..self.quick.len())
                .filter(|&i| self.quick[i].enabled)
                .map(Target::Quick),
        );
        out.extend((0..self.tabs.len()).map(Target::Tab));
        for (g, gl) in l.groups.iter().enumerate() {
            group_stops(g, gl.folded, &mut out);
        }
        out
    }

    fn focus_key(&mut self, l: &Layout, k: Key, cx: &MenuCtx) -> Action {
        let Some(f) = self.focus else {
            return Action::None;
        };
        let stops = self.stops(l);
        let at = stops.iter().position(|&t| t == f);
        let step = |d: isize| -> Option<Target> {
            let n = stops.len() as isize;
            (n > 0).then(|| stops[(at.map_or(-1, |i| i as isize) + d).rem_euclid(n) as usize])
        };
        let opens = |t: Target| {
            self.target_command(t)
                .is_some_and(|c| matches!(c.kind, Kind::Menu(_) | Kind::Split(_)))
        };
        let to = match k {
            Key::Right | Key::Next => step(1),
            Key::Left | Key::Prev => step(-1),
            Key::Up if !self.top_row(f) && self.drawer.is_none() => Some(Target::Tab(self.current)),
            Key::Up => step(-1),
            Key::Down if self.top_row(f) => {
                if let Target::Tab(i) = f
                    && l.panel.is_none()
                {
                    self.current = i;
                    return self.enter(l, cx);
                }
                stops
                    .iter()
                    .copied()
                    .find(|t| !self.top_row(*t))
                    .or(Some(f))
            }
            Key::Down if opens(f) => {
                let t = match self.target_command(f).map(|c| &c.kind) {
                    Some(Kind::Split(_)) => match f {
                        Target::Command { group, command, .. } => Target::Command {
                            group,
                            command,
                            piece: Piece::Drop,
                        },
                        t => t,
                    },
                    _ => f,
                };
                return self.activate(l, t, true, cx);
            }
            Key::Down => step(1),
            Key::Enter | Key::Char(' ') => return self.enter(l, cx),
            Key::Escape => {
                if let Some(d) = self.drawer.take() {
                    self.pressed = None;
                    self.focus = Some(d.group.map_or(Target::Tab(self.current), Target::Group));
                } else {
                    self.focus = None;
                }
                return Action::Redraw;
            }
            Key::Char(_) => return Action::Redraw,
        };
        self.focus = to;
        Action::Redraw
    }

    /// Enter on the focus: it is pressed as its key tip would; a drawer it opens takes the focus.
    fn enter(&mut self, l: &Layout, cx: &MenuCtx) -> Action {
        let Some(f) = self.focus else {
            return Action::None;
        };
        let out = self.activate(l, f, true, cx);
        if self.drawer.is_some() && matches!(f, Target::Group(_) | Target::Tab(_)) {
            self.focus = self.stops(l).first().copied();
        }
        if matches!(out, Action::Run(_) | Action::Swatch { .. }) && self.drawer.is_none() {
            self.focus = None;
        }
        out
    }
}
