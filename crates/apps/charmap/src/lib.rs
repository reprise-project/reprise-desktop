#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("charmap");

use repriseapp::formscroll;
use repriseapp::keys::{dialog_key, form_input};
use repriseapp::listjob::Job;
use repriseapp::{
    App, BTN_LEFT, Ctx, Event, Extended, KeyInput, PointerInput, Reader, Reply, WinId,
};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::charmap::{self, CharMap, Hit};
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::scrollbar::RowBar;
use reprisekit::gridstep::Step;
use reprisekit::pointer::DoubleClick;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::{EditKey, keysym};
use reprisekit::theme::FontConfig;
use reprisekit::tr;

/// A running look for characters in the other fonts ([`reprisekit::text::family_with_most`]).
struct Elsewhere {
    query: String,
    font: usize,
    found: Job<Option<(String, usize)>>,
}

struct CharMapWindow {
    map: CharMap,
    fonts: Vec<String>,
    font: usize,
    glyphs: TextRenderer,
    form: Form,
    grid_focus: bool,
    clicks: DoubleClick<usize>,
    bar: RowBar,
    elsewhere: Option<Elsewhere>,
}

fn load(family: &str) -> TextRenderer {
    TextRenderer::load(&FontConfig {
        family: vec![family.to_string()],
        antialias: true,
        ..FontConfig::default()
    })
}

impl CharMapWindow {
    fn new(fonts: Vec<String>, font: usize) -> CharMapWindow {
        let glyphs = fonts.get(font).map_or_else(|| load(""), |f| load(f));
        let map = CharMap::new(glyphs.chars());
        CharMapWindow {
            form: charmap::form(&fonts, font, &map),
            map,
            fonts,
            font,
            glyphs,
            grid_focus: true,
            clicks: DoubleClick::default(),
            bar: RowBar::default(),
            elsewhere: None,
        }
    }

    /// One look at a time: a change while one runs is followed by another look.
    fn look_elsewhere(&mut self, ctx: &Ctx) {
        // What the last search or font found is no answer to this one.
        self.form.set_text(charmap::OTHERS, "");
        if !self.map.query.trim().is_empty() && self.elsewhere.is_none() {
            let (query, chars) = (self.map.query.clone(), self.map.chars.clone());
            let shown = self.fonts.get(self.font).cloned().unwrap_or_default();
            self.elsewhere = Some(Elsewhere {
                query: query.clone(),
                font: self.font,
                found: Job::spawn(Some(&ctx.wake), move || {
                    reprisekit::text::family_with_most(&charmap::others(&query, &chars), &shown)
                }),
            });
        }
    }

    fn looked(&mut self, ctx: &Ctx) -> Reply {
        let Some((found, e)) = (self.elsewhere.as_ref()).and_then(|e| Some((e.found.take()?, e)))
        else {
            return Reply::none();
        };
        let current = e.query == self.map.query && e.font == self.font;
        self.elsewhere = None;
        match current {
            true => charmap::say_others(&mut self.form, &self.map, found.as_ref()),
            false => self.look_elsewhere(ctx),
        }
        Reply::redraw()
    }

    fn set_font(&mut self, font: usize, ctx: &Ctx) {
        let Some(family) = self.fonts.get(font) else {
            return;
        };
        self.font = font;
        self.glyphs = load(family);
        self.map.set_chars(self.glyphs.chars());
        self.map.follow(self.rows(ctx));
        charmap::follow(&mut self.form, &self.map);
    }

    /// The client may be shorter than asked; a grid that lost rows scrolls the pick back into view.
    fn fit(&mut self, ctx: &Ctx) {
        let before = self.rows(ctx);
        charmap::fit_height(&mut self.form, ctx.forms().text, ctx.size.1);
        let rows = self.rows(ctx);
        self.map.scroll(0, rows);
        if rows < before {
            self.map.follow(rows);
        }
    }

    fn grid(&self, ctx: &Ctx) -> Option<charmap::Layout> {
        charmap::grid_layout(&self.form, &ctx.forms().controls())
    }

    fn rows(&self, ctx: &Ctx) -> usize {
        self.grid(ctx).map_or(1, |l| l.rows)
    }

    fn focus_grid(&mut self) {
        self.grid_focus = true;
        self.form.set_focus(None);
    }

    fn append_picked(&mut self) -> Reply {
        if let Some(ch) = self.map.picked() {
            charmap::append(&mut self.form, ch);
        }
        Reply::redraw()
    }

    fn copy(&self) -> Reply {
        let text = self.form.edit_text(charmap::TO_COPY);
        Reply { copy: (!text.is_empty()).then(|| text.to_string()), ..Reply::redraw() }
    }

    fn form_event(&mut self, ev: form::Event, ctx: &Ctx) -> Reply {
        match ev {
            form::Event::Changed(charmap::FONT) => {
                if let Some(i) = self.form.combo_selected(charmap::FONT) {
                    self.set_font(i, ctx);
                    self.look_elsewhere(ctx);
                }
                Reply::redraw()
            }
            form::Event::Changed(charmap::BLOCK) => {
                self.map.set_block(charmap::picked_block(&self.form));
                self.map.top = 0;
                self.map.follow(self.rows(ctx));
                charmap::follow(&mut self.form, &self.map);
                Reply::redraw()
            }
            form::Event::Changed(charmap::SEARCH) => {
                let query = self.form.edit_text(charmap::SEARCH).to_string();
                self.map.set_query(&query);
                self.map.top = 0;
                self.map.follow(self.rows(ctx));
                charmap::follow(&mut self.form, &self.map);
                self.look_elsewhere(ctx);
                Reply::redraw()
            }
            form::Event::Pressed(charmap::SELECT) => self.append_picked(),
            form::Event::Pressed(charmap::COPY) => self.copy(),
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn grid_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let step = match k.sym {
            keysym::RETURN | keysym::KP_ENTER | keysym::SPACE => return Some(self.append_picked()),
            _ if k.edit == Some(EditKey::Copy) => {
                return Some(Reply { copy: self.map.picked().map(String::from), ..Reply::none() });
            }
            sym => Step::of_key(sym)?,
        };
        let rows = self.rows(ctx);
        self.map.step(step, rows);
        charmap::follow(&mut self.form, &self.map);
        Some(Reply::redraw())
    }

    fn key(&mut self, k: &KeyInput, ev: &Event, ctx: &Ctx) -> Reply {
        let tab = matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB);
        let back = k.sym == keysym::ISO_LEFT_TAB || k.mods.shift;
        if self.grid_focus && !k.mods.alt {
            if tab {
                self.grid_focus = false;
                self.form.focus_edge(back);
                return Reply::redraw();
            }
            if let Some(r) = self.grid_key(k, ctx) {
                return r;
            }
        }
        // Tab past the form's last control (or Shift+Tab before its first) reaches the grid.
        if tab && !self.grid_focus && !self.form.popup_open() {
            if !self.form.tab_no_wrap(back) {
                self.focus_grid();
            }
            return Reply::redraw();
        }
        if self.grid_focus && dialog_key(k).is_some_and(|d| matches!(d, form::Key::Access(_))) {
            self.grid_focus = false;
        }
        let reply = match form_input(&mut self.form, ev, ctx) {
            Some(e) => self.form_event(e, ctx),
            None => Reply::none(),
        };
        if self.form.focus().is_some() {
            self.grid_focus = false;
        }
        reply
    }

    fn pointer(&mut self, p: &PointerInput, ev: &Event, ctx: &Ctx) -> Reply {
        let Some(lay) = self.grid(ctx) else {
            return Reply::none();
        };
        let cm = ctx.forms().controls();
        let popup = self.form.popup_open();
        match *p {
            PointerInput::Press { x, y, button: BTN_LEFT, time, .. } if !popup => {
                match charmap::hit(&self.map, &lay, &cm, x, y) {
                    Some(Hit::Cell(i)) => {
                        self.focus_grid();
                        self.map.selected = Some(i);
                        charmap::follow(&mut self.form, &self.map);
                        if self.clicks.press(i, ctx.theme.metrics.click(x, y, time)) {
                            self.append_picked();
                        }
                        return Reply::redraw();
                    }
                    Some(Hit::Bar(hit)) => {
                        let by = self.bar.press(hit).by(1, lay.rows as i64);
                        self.map.scroll(by, lay.rows);
                        return Reply { tick: self.bar.ticking(), ..Reply::redraw() };
                    }
                    None if lay.frame.contains(x, y) => {
                        self.focus_grid();
                        return Reply::redraw();
                    }
                    None => {}
                }
            }
            PointerInput::Motion { x, y } if self.bar.holding() => {
                self.bar.hover(match charmap::hit(&self.map, &lay, &cm, x, y) {
                    Some(Hit::Bar(hit)) => Some(hit),
                    _ => None,
                });
                let parts = lay.bar_parts(&self.map, cm.thumb_min);
                let total = self.map.rows();
                if let Some(top) = self.bar.drag(&parts, (x, y), lay.rows, total) {
                    self.map.scroll_to(top, lay.rows);
                }
                return Reply::redraw();
            }
            PointerInput::Release { button: BTN_LEFT, .. } if self.bar.release() => {
                return Reply::redraw();
            }
            PointerInput::Scroll { x, y, rows } if !popup && lay.frame.contains(x, y) => {
                return Reply::redraw_if(self.map.scroll(i64::from(rows), lay.rows));
            }
            _ => {}
        }
        let reply = match form_input(&mut self.form, ev, ctx) {
            Some(e) => self.form_event(e, ctx),
            None => Reply::none(),
        };
        if self.form.focus().is_some() {
            self.grid_focus = false;
        }
        reply
    }
}

impl App for CharMapWindow {
    fn title(&self) -> String {
        tr!("name")
    }

    fn app_id(&self) -> String {
        "reprise.charmap".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(charmap::CLIENT)
    }

    fn event(&mut self, _win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.fit(ctx);
        match &ev {
            Event::Key(k) => self.key(k, &ev, ctx),
            Event::Pointer(p) => self.pointer(p, &ev, ctx),
            Event::CloseRequest => Reply::quit(),
            Event::Wake => self.looked(ctx),
            Event::Tick if self.bar.ticking() => {
                let by = self.bar.tick(std::time::Instant::now());
                let moved = self.grid(ctx).is_some_and(|lay| self.map.scroll(by, lay.rows));
                Reply { redraw: moved, tick: true, ..Reply::none() }
            }
            _ => match form_input(&mut self.form, &ev, ctx) {
                Some(e) => self.form_event(e, ctx),
                None => Reply::none(),
            },
        }
    }

    fn draw(&mut self, _win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.fit(ctx);
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), forms.colors.button_face);
        let p = forms.paint();
        charmap::draw_window(
            c,
            &ctx.text,
            &self.glyphs,
            &p,
            &self.form,
            &self.map,
            self.grid_focus,
            forms.fonts.size_px,
        );
    }
}

impl Extended for CharMapWindow {
    fn fonts_landed(&mut self, ctx: &mut Ctx) {
        self.set_font(self.font, ctx);
    }

    fn fixed(&self) -> bool {
        true
    }

    fn reader(&mut self, _win: WinId, act: Reader, ctx: &Ctx) -> bool {
        let changed = formscroll::reader(None, &mut self.form, act, ctx);
        self.grid_focus &= self.form.focus().is_none();
        changed
    }

    fn access(&mut self, _win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        let focus = charmap::access_window(
            &self.form,
            &self.map,
            self.grid_focus,
            tree,
            ROOT,
            &ctx.text,
            forms.fonts.size_px,
            &forms.controls(),
        );
        if let Some(f) = focus {
            tree.set_focus(f);
        }
    }
}

pub fn main(_args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let fonts = reprisekit::text::families();
    let ui = repriseapp::start_forms().fonts.family;
    let font = ui.iter().find_map(|f| fonts.iter().position(|g| g == f)).unwrap_or(0);
    repriseapp::run(Box::new(CharMapWindow::new(fonts, font))).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests;
