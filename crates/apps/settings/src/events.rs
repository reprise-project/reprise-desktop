//! Routing events: the sheet's controls, its keys and each dialog window.

use crate::backuphost::Then;
use crate::registry::{self, Page};
use crate::{
    ADD_ITEM_WIN, ADD_WIN, CHOOSER_WIN, COLOR_WIN, FONT_WIN, LAYOUT_WIN, PROMPTS_WIN, RENAME_WIN,
    RULE_WIN, SAVER_WIN, SHORTCUT_WIN, SettingsApp, additem, appearancepage, backgroundpage,
    defaultspage, displayhost, displaypage, filepick::Pick, fonthost, layoutdlg, magnifierpage,
    menupage, notifypage, pages, quickpage, regionpage, renamedlg, saverdlg, saverpage,
};
use repriseapp::keys::{BTN_EXTRA, BTN_SIDE, dialog_key, form_clipboard};
use repriseapp::{
    BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Ctx, Event, KeyInput, PointerInput, Reply, WinId,
};
use reprisekit::controls::form;
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::propsheet::{self, RowAsk, RowPointer};
use reprisekit::textedit::{EditKey, keysym};
use reprisekit::tr;

impl SettingsApp {
    pub(crate) fn sheet_event(&mut self, ev: propsheet::Event) -> Reply {
        if self.custom_glass(&ev) {
            return Reply::redraw_all();
        }
        match ev {
            propsheet::Event::None => Reply::none(),
            propsheet::Event::Redraw => Reply::redraw(),
            propsheet::Event::Page(p, form::Event::Changed(id)) => {
                if p == Page::Display.index()
                    && displaypage::read(&mut self.display.model, &self.sheet.pages[p], id)
                {
                    return self.display_changed();
                }
                if p == Page::DefaultPrograms.index() {
                    return self.defaults_changed(id);
                }
                if p == Page::Tablet.index() {
                    return self.tablet_changed(id);
                }
                if p == Page::LoginManager.index() {
                    self.login_changed(id);
                    return Reply::redraw();
                }
                if p == Page::RegionLanguage.index() {
                    self.region_changed();
                    return Reply::redraw();
                }
                if p == Page::Notifications.index()
                    && [
                        notifypage::PROGRAMS,
                        notifypage::BALLOONS,
                        notifypage::SOUNDS,
                    ]
                    .contains(&id)
                {
                    return self.notify_changed(id);
                }
                if p == Page::Privacy.index() && id == crate::clipaccess::LIST {
                    return self.clip_changed();
                }
                if p == Page::Search.index() && id == crate::providerpage::LIST {
                    return self.providers_changed();
                }
                if p == Page::WindowRules.index() && id == crate::rulespage::LIST {
                    return self.rules_picked();
                }
                if id == pages::REMOTE_ALLOW {
                    self.remote_toggled();
                    return Reply::redraw();
                }
                if id == pages::REMOTE_PRINT {
                    self.show_remote(self.selected_client());
                    return Reply::redraw();
                }
                if id == magnifierpage::READER {
                    self.reader_toggled();
                    return Reply::redraw();
                }
                if id == magnifierpage::READER_LOGON {
                    self.reader_logon_toggled();
                    return Reply::redraw();
                }
                if id == pages::AIRPLANE {
                    self.airplane_toggled();
                    return Reply::redraw();
                }
                if pages::is_proxy(id) {
                    self.proxy_changed();
                    return Reply::redraw();
                }
                if id == pages::TB_LIST {
                    return self.thunderbolt_picked();
                }
                if p == Page::Background.index() && id == backgroundpage::POSITION {
                    self.pick_position();
                    pages::follow(&mut self.sheet, &self.want);
                    self.show_monitor();
                    self.sync_apply();
                    return Reply::redraw();
                }
                // Only the control just worked is read back: reading all would write clamped values for keys the control cannot show.
                let from = self.want.interface.clone();
                let from_style = self.want.glass_style.clone();
                let held = self.desktop_keys_on();
                pages::read_one(&self.sheet, id, &mut self.want);
                if self.desktop_keys_on() != held {
                    self.fill_shortcuts();
                }
                if self.want.interface != from {
                    self.interface_moved(&from);
                }
                if self.want.glass_style != from_style {
                    self.style_moved(&from_style);
                }
                if p == Page::Appearance.index() {
                    match id {
                        appearancepage::FACE_LIGHT | appearancepage::FACE_DARK => {
                            self.face_picked = true
                        }
                        appearancepage::MODE => self.show_mode_face(),
                        _ => {}
                    }
                }
                if id == saverpage::SAVER {
                    let row = self.sheet.pages[Page::ScreenSaverLock.index()].combo_selected(id);
                    saverpage::pick(&mut self.want, row.unwrap_or(0));
                }
                if id == saverpage::AWAY {
                    let row = self.sheet.pages[Page::ScreenSaverLock.index()].combo_selected(id);
                    saverpage::pick_away(&self.away_devices, &mut self.want, row.unwrap_or(0));
                }
                if id == saverpage::WAIT
                    && let Some(form::Control::UpDown(u)) = self.sheet.pages
                        [Page::ScreenSaverLock.index()]
                    .item(id)
                    .map(|i| &i.control)
                {
                    saverpage::set_wait(&mut self.want, u.value() as i64);
                }
                if id == backgroundpage::MODE {
                    self.pick_mode();
                    self.want_preview();
                }
                if id == backgroundpage::WALLPAPER {
                    self.pick_wallpaper();
                    self.want_preview();
                }
                if id == backgroundpage::USE_FOR {
                    pages::follow(&mut self.sheet, &self.want);
                    self.fill_wallpapers();
                    self.want_preview();
                }
                pages::follow(&mut self.sheet, &self.want);
                self.show_monitor();
                self.sync_apply();
                Reply::redraw()
            }
            propsheet::Event::Page(p, form::Event::Pressed(id)) if self.color_button(p, id) => {
                self.open_color(p, id);
                Reply::redraw_all()
            }
            propsheet::Event::Page(_, form::Event::Pressed(id))
                if let Some((program, args)) = pages::program_for(id) =>
            {
                self.open_program(program, args)
            }
            propsheet::Event::Page(_, form::Event::Pressed(id)) => match id {
                pages::EDIT_FILE => self.edit_file(),
                propsheet::RESTORE => {
                    self.ask_restore();
                    Reply::redraw_all()
                }
                pages::BACKUP_EXPORT | pages::BACKUP_IMPORT => {
                    let pick = match id {
                        pages::BACKUP_EXPORT => Pick::Export,
                        _ => Pick::Import,
                    };
                    self.open_add(pick);
                    Reply::redraw_all()
                }
                regionpage::SYSTEM => {
                    self.region_to_system();
                    Reply::redraw()
                }
                pages::LOGIN_BROWSE => {
                    self.open_add(Pick::LoginBackground);
                    Reply::redraw_all()
                }
                pages::LOGIN_USE_DISPLAYS => {
                    self.login_use_displays();
                    Reply::redraw_all()
                }
                pages::LOGIN_RESET_DISPLAYS => {
                    self.login_reset_displays();
                    Reply::redraw()
                }
                displaypage::TEXT_SIZE_NOTE => {
                    self.open_page(Page::TextKeys, Some("text_size"));
                    Reply::redraw_all()
                }
                pages::MANAGED_NOTE => {
                    self.open_page(Page::LoginManager, Some(pages::LOGIN_REMOTE));
                    Reply::redraw_all()
                }
                pages::POINTER_SIZE_NOTE => {
                    self.open_page(Page::Cursor, Some("cursor_size"));
                    Reply::redraw_all()
                }
                displaypage::IDENTIFY => self.identify(),
                displaypage::FORGET => self.forget_layouts(),
                pages::TRAY_CUSTOMIZE => {
                    // Off the loop: the call waits on the compositor.
                    std::thread::spawn(|| {
                        if let Err(e) = reprisebus::tray::customize() {
                            log::warn!("tray Customize: {e}");
                        }
                    });
                    Reply::none()
                }
                pages::FORGET_FRAMES => {
                    // Off the loop: the call waits on the compositor.
                    std::thread::spawn(|| {
                        if let Err(e) = reprisebus::tray::forget_window_frames() {
                            log::warn!("Forget Positions: {e}");
                        }
                    });
                    Reply::none()
                }
                pages::ADD => {
                    self.open_startup_chooser();
                    Reply::redraw_all()
                }
                pages::REMOTE_DISCONNECT => {
                    self.remote_disconnect();
                    Reply::redraw()
                }
                pages::REMOTE_REGENERATE => {
                    self.ask(
                        tr!("events-new-certificate-question").into(),
                        Then::NewCertificate,
                    );
                    Reply::redraw_all()
                }
                id if let Some(target) = fonthost::Target::of_button(id) => {
                    self.open_font_dialog(target);
                    Reply::redraw_all()
                }
                saverpage::SETTINGS => {
                    let kind = saverpage::kind(&self.want);
                    self.saver_dlg = Some(saverdlg::SaverDialog::new(kind, &self.want));
                    Reply::redraw_all()
                }
                saverpage::PREVIEW => {
                    let saver = saverpage::preview(&self.want);
                    // Off the loop: the call waits on the compositor.
                    std::thread::spawn(move || {
                        if let Err(e) = reprisebus::tray::preview_screen_saver(&saver) {
                            log::warn!("screen saver Preview: {e}");
                        }
                    });
                    Reply::none()
                }
                backgroundpage::BROWSE => {
                    let pick = if backgroundpage::slideshow(&self.bg()) {
                        Pick::SlideFolder
                    } else {
                        Pick::Wallpaper
                    };
                    self.open_add(pick);
                    Reply::redraw_all()
                }
                pages::REMOVE => self.remove_picked(),
                defaultspage::CHANGE => self.open_chooser(),
                defaultspage::RESTORE => self.restore_default(),
                pages::FORGET => self.forget_permission(),
                pages::PASSWORD_PROMPTS => {
                    self.open_prompts();
                    Reply::redraw_all()
                }
                pages::TB_AUTHORIZE | pages::TB_FORGET => self.thunderbolt_pressed(id),
                pages::SOUND_PLAY => self.play_sound_event(),
                pages::THUMBS_CLEAR if self.clearing.is_none() => {
                    // Off the loop: a full cache is thousands of files.
                    self.clearing = Some(self.spawn(repriseapp::thumbs::clear_cache));
                    pages::show_clearing(
                        &mut self.sheet.pages[Page::Advanced.index()],
                        pages::Clearing::Running,
                    );
                    Reply::redraw()
                }
                pages::SC_ADD => {
                    self.open_shortcut(None);
                    Reply::redraw_all()
                }
                pages::SC_EDIT => self.edit_shortcut(),
                pages::SC_REMOVE => self.remove_shortcut(),
                pages::KB_ADD => {
                    self.add_layout = Some(layoutdlg::LayoutDialog::new(&self.xkb));
                    Reply::redraw_all()
                }
                pages::KB_REMOVE => self.remove_layout(),
                pages::KB_UP => self.move_layout_up(),
                pages::KB_DOWN => self.move_layout_down(),
                crate::providerpage::UP => self.move_provider(true),
                crate::providerpage::DOWN => self.move_provider(false),
                menupage::ADD | quickpage::ADD => {
                    let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
                    self.add_item = Some(additem::AddItemDialog::new(apps, &self.want.terminal));
                    self.add_to_quick = id == quickpage::ADD;
                    Reply::redraw_all()
                }
                quickpage::REMOVE | quickpage::UP | quickpage::DOWN => self.quick_button(id),
                menupage::RENAME => {
                    let page = &self.sheet.pages[Page::StartMenu.index()];
                    match menupage::selected_label(page, &self.want.startmenu) {
                        Some(l) => {
                            self.rename = Some(renamedlg::NameBox::new(&l));
                            Reply::redraw_all()
                        }
                        None => Reply::none(),
                    }
                }
                menupage::FOLDER | menupage::REMOVE | menupage::UP | menupage::DOWN => {
                    self.menu_button(id)
                }
                menupage::CLEAR_RECENT => {
                    match clear_recent() {
                        Ok(()) => self.sheet.pages[Page::StartMenu.index()]
                            .set_enabled(menupage::CLEAR_RECENT, false),
                        Err(e) => log::warn!("recent items: {e}"),
                    }
                    Reply::redraw()
                }
                crate::rulespage::ADD
                | crate::rulespage::EDIT
                | crate::rulespage::REMOVE
                | crate::rulespage::UP
                | crate::rulespage::DOWN => self.rules_button(id),
                _ => Reply::redraw(),
            },
            propsheet::Event::Page(..) => Reply::redraw(),
            propsheet::Event::Link(i) => self.open_link(i),
            propsheet::Event::Row => match self.sheet.take_row() {
                Some(RowAsk::Turned) => self.page_turned(),
                Some(RowAsk::Go(t)) => self.nav_go(&t),
                Some(RowAsk::Menu(m, under)) => {
                    self.nav.asked = Some((m, under));
                    Reply::redraw()
                }
                None => Reply::redraw(),
            },
            propsheet::Event::Search => {
                let query = self.sheet.row.search.text().to_owned();
                self.search(&query)
            }
            propsheet::Event::Apply => {
                if self.apply() {
                    self.display.pending = Some(displayhost::Press::Apply);
                }
                Reply::redraw()
            }
            propsheet::Event::Ok => {
                // A failed write leaves the sheet open and dirty; otherwise the outputs' answer decides when it closes (`displayflow`).
                if self.apply() {
                    self.display.pending = Some(displayhost::Press::Ok);
                }
                Reply::redraw()
            }
            propsheet::Event::Cancel => {
                // Quits at once unless a request to the outputs is out,
                // whose answer is put back first.
                self.revert();
                self.display.pending = Some(displayhost::Press::Cancel);
                Reply::redraw()
            }
        }
    }

    pub(crate) fn key(&mut self, k: KeyInput, cm: &ControlMetrics) -> Reply {
        if k.sym == keysym::ESCAPE && self.cancel_resize() {
            return Reply::redraw();
        }
        let ctrl_tab = propsheet::page_step(k.sym, k.mods.ctrl, k.mods.shift);
        if let Some(dir) = form::shove_dir(k.sym, k.mods.ctrl, k.mods.shift, k.mods.alt)
            && let Some(ev) = self.sheet.shove(dir)
        {
            return self.sheet_event(ev);
        }
        if let Some(ev) = (self.sheet).row_key(k.sym, k.mods.ctrl, k.mods.alt, k.mods.shift) {
            self.blur_side_lists();
            return self.sheet_event(ev);
        }
        if propsheet::find_key(k.sym, k.mods.ctrl, k.mods.shift, k.mods.alt) {
            let ev = self.sheet.focus_search();
            self.sheet_took_keyboard();
            return self.sheet_event(ev);
        }
        let Some(key) = dialog_key(&k) else {
            return Reply::none();
        };
        if key == form::Key::Enter && self.sheet.enter_goes_in() {
            let r = if self.side_list().is_some() {
                self.side_tab(false)
            } else {
                let ev = self.sheet.key(key, None);
                self.sheet_took_keyboard();
                self.sheet_event(ev)
            };
            self.search_opened(cm);
            return r;
        }
        if ctrl_tab.is_some() {
            self.blur_side_lists();
            let ev = self.sheet.key(key, ctrl_tab);
            self.tab_opened();
            return self.sheet_event(ev);
        }
        if let Some((_, _, focus)) = self.side_list() {
            let held = *focus;
            if let form::Key::Tab { back } = key {
                return self.side_tab(back);
            }
            if held {
                // On the Startup and permissions lists Enter stays the
                // sheet's OK.
                if key == form::Key::Enter
                    && let Some(r) = self.list_activate()
                {
                    return r;
                }
                if key == form::Key::Edit(EditKey::Delete { word: false }) {
                    match crate::registry::open(&self.sheet) {
                        Page::Shortcuts => return self.remove_shortcut(),
                        Page::Startup => return self.remove_picked(),
                        _ => {}
                    }
                }
                if let Some(r) = self.list_key(&key, cm) {
                    return r;
                }
                // A letter no row starts with would reach the page as an access key (R presses
                // Remove).
                if matches!(key, form::Key::Edit(EditKey::Insert(_))) {
                    return Reply::none();
                }
            }
        }
        let from_field = key == form::Key::Enter && self.sheet.search_focused;
        let ev = self.sheet.key(key, None);
        self.sheet_took_keyboard();
        if from_field && self.sheet.tabs.focused {
            self.search_opened(cm);
        }
        self.sheet_event(ev)
    }

    pub(crate) fn route(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.err_icon = Some(ctx.box_icon(repriseapp::ERROR_ICON));
            self.info_icon = Some(ctx.box_icon(repriseapp::INFO_ICON));
            self.display.icon = Some(ctx.box_icon(repriseapp::QUESTION_ICON));
        }
        if matches!(ev, Event::Wake) {
            return self.wake();
        }
        self.fit_columns(&ctx.forms(), &ctx.text);
        if self.wallpaper_icons.is_none() {
            self.load_wallpaper_icons(ctx);
        }
        self.add_host.icons.prime(&mut ctx.icons);
        if let Some(reason) = self.open_error.take() {
            self.fail(&reason);
        }
        if self.error.owns(win) {
            return self.error_event(win, ev, ctx);
        }
        if self.asking.owns(win) {
            return self.ask_event(win, ev, ctx);
        }
        if win == ADD_WIN {
            return self.add_event(ev, ctx);
        }
        if win == SHORTCUT_WIN {
            return self.shortcut_event(ev, ctx);
        }
        if win == COLOR_WIN {
            return self.color_event(ev, ctx);
        }
        if win == LAYOUT_WIN {
            return self.add_layout_event(ev, ctx);
        }
        if win == ADD_ITEM_WIN {
            return self.add_item_event(ev, ctx);
        }
        if win == RENAME_WIN {
            return self.rename_event(ev, ctx);
        }
        if win == FONT_WIN {
            return self.font_dialog_event(ev, ctx);
        }
        if win == SAVER_WIN {
            return self.saver_dlg_event(ev, ctx);
        }
        if win == RULE_WIN {
            return self.rule_dlg_event(ev, ctx);
        }
        if win == PROMPTS_WIN {
            return self.prompts_dlg_event(ev, ctx);
        }
        if win == displayhost::MONITOR_WIN {
            return self.monitor_event(ev, ctx);
        }
        if win == CHOOSER_WIN {
            return self.chooser_event(ev, ctx);
        }
        let px = self.sheet.open().units().px(ctx.theme.fonts.size_px);
        if self.sheet.tabs.open != Page::Startup.index() {
            self.focus_list(false);
        }
        if self.sheet.tabs.open != Page::Shortcuts.index() {
            self.focus_shortcuts(false);
        }
        if self.sheet.tabs.open != Page::DefaultPrograms.index() {
            self.focus_types(false);
        }
        if self.sheet.tabs.open != Page::Privacy.index() {
            self.focus_permissions(false);
        }
        match ev {
            Event::Heads(heads) => self.heads_changed(heads, &mut ctx.heads),
            Event::HeadsApplied { serial, ok } => self.heads_applied(serial, ok, &mut ctx.heads),
            Event::TrialEnded(end) => self.trial_ended(end),
            Event::Tick => {
                let mut r = self.display_tick(&mut ctx.heads);
                self.saver_ticking = false;
                if self.saver_tick(ctx) {
                    r.tick = true;
                    r.redraw = true;
                }
                if self.sheet.ticking() {
                    r.redraw |=
                        self.sheet.tick(std::time::Instant::now()) == propsheet::Event::Redraw;
                    r.tick = true;
                }
                r
            }
            Event::CloseRequest => {
                self.close_login();
                self.display_close(&mut ctx.heads)
            }
            Event::Blink => {
                self.sheet.open_mut().blink(ctx.caret_on);
                Reply::redraw()
            }
            Event::Key(k) if self.nav.menu.is_some() => {
                self.nav_menu_key(&k, ctx).unwrap_or_else(Reply::none)
            }
            Event::Pointer(PointerInput::Press { x, y, .. }) if self.nav.menu.is_some() => {
                self.nav_menu_press(x, y, ctx).unwrap_or_else(Reply::none)
            }
            Event::Pointer(PointerInput::Motion { x, y }) if self.nav.menu.is_some() => {
                self.nav_menu_motion(x, y, ctx).unwrap_or_else(Reply::none)
            }
            Event::Pointer(PointerInput::Press {
                button: button @ (BTN_SIDE | BTN_EXTRA),
                ..
            }) => {
                let ev = self
                    .sheet
                    .history_step(if button == BTN_SIDE { -1 } else { 1 });
                self.sheet_event(ev)
            }
            Event::Key(k)
                if k.sym == keysym::F5 && registry::open(&self.sheet) == Page::Privacy =>
            {
                self.permissions_due = true;
                Reply::none()
            }
            Event::Key(k) => {
                let field = self.sheet.focused_edit();
                let clip = form_clipboard(field, &Event::Key(k.clone()));
                self.key(k, &ctx.forms().controls()).with_clipboard(clip)
            }
            Event::Pasted(text) | Event::PastedPrimary(text) => {
                let ev = self.sheet.paste(text);
                self.sheet_event(ev)
            }
            Event::FieldDropped(e) => {
                let ev = self.sheet.dropped(e);
                self.sheet_event(ev)
            }
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time,
                mods,
            }) => {
                let row =
                    self.sheet
                        .row_pointer(RowPointer::Press(x, y, mods.shift), &ctx.text, px);
                if let (Some(ev), _) = row {
                    self.sheet_took_keyboard();
                    return self.sheet_event(ev);
                }
                // A combo's list dropped over the side list covers it.
                let dropped = self.sheet.open().popup_open();
                if !dropped && self.over_side_list(x, y, ctx) {
                    return self.list_press(x, y, time, ctx);
                }
                let hit = self.sheet.hit(x, y, &ctx.text, px);
                let on_folder = matches!(hit, Some(propsheet::Hit::Control(h))
                    if self.sheet.open().items[h.item].id == pages::CLICK_TEST);
                let double_ms = self.want.double_click_ms.clamp(0, i32::MAX.into()) as i32;
                let at = reprisekit::pointer::Click {
                    double_ms,
                    ..ctx.theme.metrics.click(x, y, time)
                };
                let turned = self.click_test.press(on_folder, at);
                let page_row = matches!(hit, Some(propsheet::Hit::Tab(_)));
                let was = self.sheet.tabs.open;
                let at = ctx.theme.metrics.click(x, y, time);
                let ev = self.sheet.press(hit, at, mods.shift);
                self.sheet_took_keyboard();
                if self.sheet.tabs.open != was
                    && !self.sheet.tabs.focused
                    && !self.sheet.search_focused
                {
                    self.blur_side_lists();
                    self.tab_opened();
                }
                if page_row {
                    self.search_opened(&ctx.forms().controls());
                }
                let r = self.sheet_event(ev);
                Reply {
                    tick: r.tick || self.sheet.ticking(),
                    redraw: r.redraw || turned,
                    ..r
                }
            }
            Event::Pointer(PointerInput::Motion { x, y }) => {
                let (_, row) = self
                    .sheet
                    .row_pointer(RowPointer::Motion(x, y), &ctx.text, px);
                let pointer = (self.sheet.row_shape(x, y, &ctx.text, px))
                    .unwrap_or_else(|| self.list_shape(x, y, ctx));
                let changed = self.list_hover(x, y, ctx);
                if let Some(r) = self.list_motion(x, y, &ctx.forms().controls()) {
                    return Reply {
                        redraw: r.redraw || row,
                        changed,
                        pointer,
                        ..r
                    };
                }
                let hit = self.sheet.hit(x, y, &ctx.text, px);
                let ev = self.sheet.motion(x, y, hit);
                let r = self.sheet_event(ev);
                Reply {
                    redraw: r.redraw || row,
                    changed,
                    pointer,
                    ..r
                }
            }
            Event::Pointer(PointerInput::Leave) => {
                let (_, row) = self.sheet.row_pointer(RowPointer::Leave, &ctx.text, px);
                let lit = self.list_unhover(false, ctx) || row;
                let ev = self.sheet.leave();
                let r = self.sheet_event(ev);
                Reply {
                    redraw: r.redraw || lit,
                    ..r
                }
            }
            Event::Pointer(PointerInput::Scroll { x, y, rows }) => {
                let hit = self.sheet.hit(x, y, &ctx.text, px);
                let ev = self.sheet.wheel(hit, rows);
                if ev != propsheet::Event::None {
                    return self.sheet_event(ev);
                }
                self.list_wheel(x, y, rows, ctx)
            }
            Event::Pointer(PointerInput::Release {
                x,
                y,
                button: BTN_LEFT,
                ..
            }) => {
                let row = self
                    .sheet
                    .row_pointer(RowPointer::Release(x, y), &ctx.text, px);
                if let (Some(ev), _) = row {
                    return self.sheet_event(ev);
                }
                let lit = self.list_unhover(true, ctx);
                if let Some(r) = self.list_release(x, y, &ctx.forms().controls()) {
                    return r;
                }
                let ev = self.sheet.release();
                repriseapp::keys::note_pick(self.sheet.settle_pick());
                let r = self.sheet_event(ev);
                Reply {
                    redraw: r.redraw || lit,
                    ..r
                }
            }
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_RIGHT,
                ..
            }) => {
                let hit = self.sheet.hit(x, y, &ctx.text, px);
                let ev = self.sheet.right_press(hit);
                if !self.over_side_list(x, y, ctx) {
                    self.sheet_took_keyboard();
                }
                self.sheet_event(ev)
            }
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_MIDDLE,
                ..
            }) => {
                if !repriseapp::keys::sheet_middle_press(&mut self.sheet, x, y, ctx, px) {
                    return Reply::none();
                }
                self.sheet_took_keyboard();
                Reply::redraw()
            }
            Event::KeyUp(k) if keysym::is_shift(k.sym) => {
                repriseapp::keys::note_pick(self.sheet.settle_pick());
                Reply::none()
            }
            _ => Reply::none(),
        }
    }
}

/// Clear Recent Items: forgets the recently used files and the places programs keep for them.
fn clear_recent() -> std::io::Result<()> {
    reprisefs::recent::clear()?;
    repriseconf::statefile::clear_recent()
}
