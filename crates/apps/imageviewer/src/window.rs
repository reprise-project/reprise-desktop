//! The main window: the menu bar, the toolbar (or the command bar), the picture's box, the status
//! bar and the strip, drawn and named.

use super::*;
use reprisekit::access::ROOT;
use reprisekit::controls::imageview::{self, Layout, Source};
use reprisekit::controls::menubar;
use reprisekit::controls::picturebar;
use reprisekit::controls::statusbar::{self, Panel, StatusBar};
use reprisekit::theme::Color;
use std::hash::{Hash, Hasher};

/// The status bar's panels after the name: position in the folder, dimensions, file size, zoom.
const PANELS: [i32; 4] = [80, 110, 80, 60];
/// The client size a window opens at.
pub(crate) const OPENING: (i32, i32) = (720, 540);
/// The smallest client while the crop's bar is up: it shows whole with some of the picture under it.
pub(crate) const CROP_MIN: (i32, i32) = (240, 280);

impl Viewer {
    pub(crate) fn client(&self, ctx: &Ctx) -> Rect {
        Rect::new(0, 0, ctx.size.0, ctx.size.1)
    }

    pub(crate) fn bar_layout(&self, ctx: &Ctx) -> menubar::Layout {
        self.bar
            .layout(
                &ctx.text,
                ctx.theme.fonts.size_px,
                self.client(ctx),
                &ctx.theme.controls(),
            )
            .reaching(ctx.menu_within())
    }

    /// The menu bar shows: out of full screen, while [`repriseapp::cmdbar::menu_shown`] shows it.
    pub(crate) fn menu_shown(&self, ctx: &Ctx) -> bool {
        !self.full && repriseapp::cmdbar::menu_shown(&ctx.theme, &self.bar, self.menu_kept)
    }

    pub(crate) fn menu_h(&self, ctx: &Ctx) -> i32 {
        match self.menu_shown(ctx) {
            true => menubar::bar_h(&ctx.theme.controls()),
            false => 0,
        }
    }

    /// The picture's box: the client under the toolbar or the command bar and over the status bar
    /// and the strip, all of it full screen.
    pub(crate) fn box_rect(&self, ctx: &Ctx) -> Rect {
        let c = self.client(ctx);
        if self.full {
            return c;
        }
        let cm = ctx.theme.controls();
        let top = (self.chrome(ctx).map(|ch| ch.bottom))
            .or_else(|| self.cmdbar_layout(ctx).map(|l| l.bar.bottom()))
            .unwrap_or(0);
        let bottom = self.strip_h(ctx)
            + if self.status_bar {
                statusbar::height(&cm)
            } else {
                0
            };
        let top = top + self.crop_bar_h(ctx);
        Rect::new(c.x, c.y + top, c.width, (c.height - top - bottom).max(0))
    }

    fn strip_h(&self, ctx: &Ctx) -> i32 {
        if self.glass(ctx) {
            picturebar::HEIGHT
        } else {
            0
        }
    }

    /// The client size that shows the picture the window launched on at 100%, once, while the
    /// window is at its own size; the host holds it inside the screen's work area. Never smaller.
    pub(crate) fn grown(&mut self, ctx: &Ctx) -> Option<(i32, i32)> {
        if self.grow != Grow::Due {
            return None;
        }
        self.grow = Grow::Done;
        if !ctx.at_pick || ctx.maximized || self.full {
            return None;
        }
        let (w, h) = self.view.shown_size();
        let d = self.device_scale();
        let b = self.box_rect(ctx);
        let want = (
            (w as f64 / d).ceil() as i32 + ctx.size.0 - b.width,
            (h as f64 / d).ceil() as i32 + ctx.size.1 - b.height,
        );
        let size = (want.0.max(ctx.size.0), want.1.max(ctx.size.1));
        if size == ctx.size {
            return None;
        }
        self.pick = size;
        Some(size)
    }

    /// Device px per logical px the picture lays out at: the output's own where the host shows
    /// it in a layer, so 100% is one picture px per device px at a fractional scale too.
    fn device_scale(&self) -> f64 {
        self.fraction.unwrap_or(self.scale.max(1) as f64)
    }

    pub(crate) fn view_layout(&self, ctx: &Ctx) -> Layout {
        imageview::layout_at(
            &self.view,
            self.box_rect(ctx),
            self.scale,
            self.device_scale(),
            &ctx.theme.controls(),
        )
    }

    pub(crate) fn zoom_step(&mut self, up: bool, at: Option<(i32, i32)>, ctx: &Ctx) {
        let lay = self.view_layout(ctx);
        self.view.zoom_step(up, at, &lay);
    }

    /// Ask the worker for the scaled copy a zoom under 100% shows, once per picture, turn and size.
    fn want_render(&mut self, lay: &Layout) {
        let Some(p) = &self.picture else {
            return;
        };
        if p.animated() || lay.scale >= 1.0 {
            return;
        }
        let key = RenderKey {
            generation: self.generation,
            turns: self.view.turns,
            size: lay.content,
        };
        if self.asked == Some(key) {
            return;
        }
        self.asked = Some(key);
        let picture = p.frames[0].0.clone();
        self.send(Job::Render { key, picture });
    }

    fn ground(&self, ctx: &Ctx) -> Color {
        if self.full {
            return Color::rgb(0, 0, 0);
        }
        (picturebar::ground(&ctx.theme.paint())).unwrap_or(ctx.theme.colors.window)
    }

    /// The picture's source for the layout `lay`: its frame, and the worker's scaled copy when it
    /// is for this picture, turn and size.
    fn source(&self, lay: &Layout) -> Option<Source<'_>> {
        let p = self.picture.as_ref()?;
        let key = RenderKey {
            generation: self.generation,
            turns: self.view.turns,
            size: lay.content,
        };
        let rendered = (self.rendered.as_ref())
            .filter(|(k, _)| *k == key)
            .map(|(_, r)| r);
        Some(Source {
            picture: &p.frames[self.frame.min(p.frames.len() - 1)].0,
            rendered,
        })
    }

    /// The window's layer: the box at the output's own pixels ([`Viewer::layer_at`]).
    pub(crate) fn draw_box_pixels(&self, c: &mut Canvas, ctx: &Ctx) {
        let (Some(at), Some(d)) = (self.layer_at, self.fraction) else {
            return;
        };
        let lay = self.view_layout(ctx);
        let Some(src) = self.source(&lay) else {
            return;
        };
        let origin = at.scaled_by(d);
        let ground = self.ground(ctx);
        imageview::draw_pixels(c, &self.view, src, &lay, ground, (origin.x, origin.y));
        self.draw_crop(c, &lay, (origin.x, origin.y));
        self.draw_caption(c, &lay, (origin.x, origin.y), ctx);
    }

    /// What [`Viewer::draw_box_pixels`] draws from, hashed: the picture and frame, whether the
    /// worker's copy of it is in, where it sits and on what ground, and the crop's frame or the
    /// caption on it.
    pub(crate) fn box_pixels_key(&self, ctx: &Ctx) -> u64 {
        let lay = self.view_layout(ctx);
        let src = self.source(&lay);
        let v = lay.view;
        let mut h = std::hash::DefaultHasher::new();
        (
            self.generation,
            self.frame,
            src.map(|s| s.rendered.is_some()),
        )
            .hash(&mut h);
        (self.view.turns, self.view.origin(&lay), lay.content).hash(&mut h);
        (
            v.x,
            v.y,
            v.width,
            v.height,
            lay.scale.to_bits(),
            lay.d.to_bits(),
        )
            .hash(&mut h);
        self.ground(ctx).hash(&mut h);
        let frame = self.crop.as_ref().map(|k| k.frame.rect());
        frame.map(|r| (r.x, r.y, r.width, r.height)).hash(&mut h);
        self.caption().hash(&mut h);
        h.finish()
    }

    pub(crate) fn draw_main(&mut self, c: &mut Canvas, ctx: &Ctx) {
        self.scale = c.scale().max(1);
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        let lay = self.view_layout(ctx);
        self.want_render(&lay);
        let ground = self.ground(ctx);
        let px = ctx.theme.fonts.size_px;
        let client = self.client(ctx);
        self.layer_at = (self.fraction.is_some() && self.picture.is_some())
            .then(|| lay.view.inset(-1).intersect(&client));
        match self.source(&lay) {
            Some(_) if self.layer_at.is_some() => imageview::draw_bars(c, &paint, &self.view, &lay),
            Some(src) => {
                imageview::draw(c, &paint, &self.view, src, &lay, ground);
                c.in_device_px(|c| {
                    self.draw_crop(c, &lay, (0, 0));
                    self.draw_caption(c, &lay, (0, 0), ctx);
                });
            }
            None => {
                let ink = if self.full {
                    Color::rgb(0xFF, 0xFF, 0xFF)
                } else {
                    ctx.theme.colors.window_text
                };
                let msg = self.blank_text();
                imageview::draw_message(c, &ctx.text, self.box_rect(ctx), &msg, (ground, ink), px);
            }
        }
        if self.full {
            return;
        }
        self.draw_crop_bar(c, ctx);
        if let Some((bar, r)) = self.status(ctx) {
            statusbar::draw(c, &ctx.text, &paint, &bar, r, px);
        }
        if let Some(ch) = self.chrome(ctx) {
            self.draw_toolbar(c, ctx, &ch, &paint);
        }
        if let Some(l) = self.cmdbar_layout(ctx) {
            self.commands.draw(c, &ctx.text, &ctx.theme, &l);
        }
        if let Some(l) = self.strip_layout(ctx) {
            self.draw_strip(c, &paint, &l);
        }
        if self.menu_shown(ctx) {
            let lay = self.bar_layout(ctx);
            self.bar.draw(c, &ctx.text, &ctx.theme, &lay);
        }
        self.draw_tip(c, ctx);
    }

    pub(crate) fn blank_text(&self) -> String {
        match &self.blank {
            Blank::Nothing => tr!("no-picture"),
            Blank::Loading => String::new(),
            Blank::Failed(e) => e.clone(),
        }
    }

    /// What the status bar's first panel says ahead of a Title: the file's name, or what there is
    /// to say instead.
    fn status_name(&self) -> String {
        match (&self.saving, &self.note) {
            (Some(_), _) => tr!("saving"),
            (None, Some(note)) => note.clone(),
            (None, None) => (self.folder.current())
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    /// The status bar's texts: name and Title (or a write running, or a note), "n of m",
    /// and for a picture that shows its dimensions, file size and zoom.
    pub(crate) fn status_texts(&self, ctx: &Ctx) -> [String; 5] {
        let name = self.status_name();
        let title = (self.picture.as_ref())
            .and_then(|p| p.title.as_ref())
            .filter(|_| self.saving.is_none() && self.note.is_none());
        let name = match title {
            Some(title) => tr!("titled", name = name, title = title.clone()),
            None => name,
        };
        let at = match self.folder.pictures.is_empty() {
            true => String::new(),
            false => self.folder.position(),
        };
        let Some(p) = &self.picture else {
            return [name, at, String::new(), String::new(), String::new()];
        };
        let (w, h) = self.view.shown_size();
        let zoom = self.view_layout(ctx).scale * 100.0;
        [
            name,
            at,
            tr!("dimensions", width = w.to_string(), height = h.to_string()),
            reprisefs::props::short_size(p.bytes),
            tr!("zoom", percent = zoom.round().to_string()),
        ]
    }

    /// The status bar and its rect. While the name would be cut, the panels after it narrow to
    /// their text, empty ones go, and then the last ones go until the name fits or stands alone. A
    /// Title takes no room from them.
    pub(crate) fn status(&self, ctx: &Ctx) -> Option<(StatusBar, Rect)> {
        if !self.status_bar || self.full {
            return None;
        }
        let [name, rest @ ..] = self.status_texts(ctx);
        let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.text);
        let fit = |text: &str| statusbar::fit_width(&ctx.text, text, px, statusbar::TEXT_PAD, u);
        let need = u.len(fit(&self.status_name()));
        let panel = |text: String, width: i32| Panel {
            text,
            width,
            pad: statusbar::TEXT_PAD,
            icon: None,
        };
        let mut panels = vec![panel(name, 0)];
        panels.extend(rest.into_iter().zip(PANELS).map(|(t, w)| panel(t, w)));
        let strip = self.strip_h(ctx);
        let mut bar = StatusBar {
            panels,
            grip: !ctx.maximized && strip == 0,
            slider: None,
        };
        let h = statusbar::height(&ctx.theme.controls());
        let r = Rect::new(0, ctx.size.1 - strip - h, ctx.size.0, h);
        let cut = |bar: &StatusBar| statusbar::layout(bar, r, u)[0].width < need;
        if cut(&bar) {
            bar.panels.retain(|p| p.width == 0 || !p.text.is_empty());
            for p in &mut bar.panels[1..] {
                p.width = p.width.min(fit(&p.text));
            }
            while bar.panels.len() > 1 && cut(&bar) {
                bar.panels.pop();
            }
        }
        Some((bar, r))
    }

    pub(crate) fn access_main(&self, tree: &mut Tree, ctx: &Ctx) {
        let menus = match self.menu_shown(ctx) {
            true => self.bar.access(&self.bar_layout(ctx), tree, ROOT),
            false => None,
        };
        self.access_toolbar(tree, ctx);
        let command = (self.cmdbar_layout(ctx)).and_then(|l| self.commands.access(&l, tree, ROOT));
        let lay = self.view_layout(ctx);
        let [name, rest @ ..] = self.status_texts(ctx);
        let picture = imageview::access(tree, ROOT, &self.view, &lay, &name);
        let framed = self.access_crop(tree, &lay, ctx);
        if let Some((bar, r)) = self.status(ctx) {
            let id = statusbar::access(&bar, r, ctx.theme.text, tree, ROOT);
            // Panels `status` dropped from the end for a long name are still read, at the bar's
            // right edge.
            let end = Rect::new(r.x + r.width, r.y, 0, r.height);
            let left_out = rest
                .iter()
                .filter(|t| !t.is_empty())
                .skip(bar.panels.len() - 1);
            for (i, text) in left_out.enumerate() {
                tree.push(
                    id,
                    ("left out", i),
                    reprisekit::access::static_text(end, text, true),
                );
            }
        }
        let strip = self.access_strip(tree, ctx);
        let popup = self.context.as_ref().map(|p| p.access(tree, ROOT));
        let focus = popup.or(menus).or(command).or(strip);
        tree.set_focus(focus.or(framed).unwrap_or(picture));
    }
}
