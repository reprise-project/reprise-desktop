//! The main window's layout, drawing and access tree: the menu bar, the six pages on a tab
//! strip, and the status bar.

use repriseapp::Ctx;
use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::{BUTTON_H, SHIELD_LEAD};
use reprisekit::controls::form::{self, Form, Item};
use reprisekit::controls::statusbar::{self, Panel, StatusBar};
use reprisekit::controls::tabstrip;
use reprisekit::controls::{listview, menubar};
use reprisekit::look::Paint;
use reprisekit::look::widgets::draw_page;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::theme::TextUnits;
use reprisekit::tr;

use crate::focus::Stop;
use crate::{Page, Reach, TaskMgr, perf};

pub const CLIENT: (i32, i32) = (760, 560);
pub const MIN: (i32, i32) = (440, 360);

pub const END_TASK: &str = "end_task";
pub const SWITCH_TO: &str = "switch_to";
pub const NEW_TASK: &str = "new_task";
pub const END_PROCESS: &str = "end_process";
pub const ALL_USERS: &str = "all_users";
pub const SYSTEM: &str = "system_services";
pub const START: &str = "start";
pub const STOP: &str = "stop";
pub const RESTART: &str = "restart";
pub const FILTER_LABEL: &str = "filter_label";
pub const FILTER: &str = "filter";
pub const FAILED: &str = "failed_only";
pub const SUMMARY: &str = "summary";
pub const DISCONNECT: &str = "disconnect";
pub const LOG_OFF: &str = "log_off";
pub const HIDE_LISTENING: &str = "hide_listening";
pub const HIDE_LOOPBACK: &str = "hide_loopback";
pub const GROUP: &str = "group_by_process";

/// The window edge to the sheet, and the sheet's edge to what it holds.
const MARGIN: i32 = 6;
const PAD: i32 = 7;
const BUTTON_W: i32 = 75;
const GAP: i32 = 6;
/// The Services page's filter row above its list: the label's least width, the field's width
/// and the least it narrows to on a narrow page, and the gap before the failed-only check box.
const FILTER_H: i32 = 21;
const FILTER_LABEL_W: i32 = 40;
const FILTER_W: i32 = 200;
const FILTER_MIN_W: i32 = 120;
const FILTER_CHECK_GAP: i32 = 12;
/// The line a Services or Networking check box takes on its own when its row does not fit.
const CHECK_LINE: i32 = 19;
/// Where the Networking page's check boxes start along a line, and the least gap after a label
/// that reaches past the next one's start.
const NET_CHECKS: [i32; 3] = [0, 130, 260];
const NET_CHECK_GAP: i32 = 12;

pub struct Layout {
    pub bar: menubar::Layout,
    pub tabs: Vec<Rect>,
    pub page: Rect,
    pub status: Rect,
    /// The list on the open page, if it has one.
    pub list: Option<Rect>,
    /// Where the Processes list sits.
    pub list_area: Rect,
    /// Where the Applications list sits, under its summary line.
    pub apps_list: Rect,
    /// The Services and Networking pages' rows, measured only when asked for.
    pub svc: Option<SvcRows>,
    pub net: Option<NetRows>,
    /// The bottom row of buttons on the pages with a list.
    pub buttons_y: i32,
    pub inner: Rect,
    pub perf: Option<perf::Layout>,
    /// How the layout's rows grew with the text; the form is placed at 100% and grows by it.
    pub text: TextUnits,
}

impl Layout {
    /// The Services rows, which a layout with [`RowLabels`] has.
    pub fn svc(&self) -> &SvcRows {
        self.svc.as_ref().expect("the Services rows")
    }

    /// The Networking rows, which a layout with [`RowLabels`] has.
    pub fn net(&self) -> &NetRows {
        self.net.as_ref().expect("the Networking rows")
    }
}

pub fn layout(t: &TaskMgr, ctx: &Ctx) -> Layout {
    let measured = matches!(t.page(), Page::Services | Page::Networking);
    let labels = measured.then(RowLabels::shown);
    layout_with(t, ctx, labels.as_ref())
}

/// The Services page's list between its filter row and its system-services check box.
pub struct SvcRows {
    pub list: Rect,
    pub filter: FilterRow,
    pub system: SystemRow,
}

/// The Networking page's list above its check boxes.
pub struct NetRows {
    pub list: Rect,
    pub checks: NetChecks,
}

/// The Services and Networking pages' labels their rows are laid out from.
pub struct RowLabels {
    pub filter: String,
    pub failed: String,
    pub system: String,
    /// Start, Stop and Restart.
    pub svc_buttons: [String; 3],
    pub net: [String; 3],
}

impl RowLabels {
    pub fn shown() -> RowLabels {
        RowLabels {
            filter: tr!("svc-filter"),
            failed: tr!("svc-failed-only"),
            system: tr!("system-services"),
            svc_buttons: [tr!("start"), tr!("stop"), tr!("restart")],
            net: [
                tr!("net-hide-listening"),
                tr!("net-hide-loopback"),
                tr!("net-group-by-process"),
            ],
        }
    }
}

/// [`layout`] with the Services and Networking rows measured from `labels`, on any page; none
/// without them.
pub(crate) fn layout_with(t: &TaskMgr, ctx: &Ctx, labels: Option<&RowLabels>) -> Layout {
    let cm = ctx.theme.controls();
    let (w, h) = ctx.size;
    let px = ctx.theme.fonts.size_px;
    let bar = (t.bar)
        .layout(&ctx.text, px, Rect::new(0, 0, w, h), &cm)
        .reaching(ctx.menu_within());
    let status_h = statusbar::height(&cm);
    let status = Rect::new(0, h - status_h, w, status_h);
    let top = menubar::bar_h(&cm) + MARGIN;
    let tab_h = ctx.theme.text.len(tabstrip::TAB_H) + 2;
    let tabs = tabstrip::layout(
        &ctx.text,
        px,
        &t.tabs,
        MARGIN,
        top,
        w - 2 * MARGIN,
        ctx.theme.text,
    );
    let page_y = tabs.iter().map(Rect::bottom).max().unwrap_or(top + tab_h);
    let page = Rect::new(
        MARGIN,
        page_y,
        (w - 2 * MARGIN).max(1),
        (status.y - MARGIN - page_y).max(1),
    );
    let inner = Rect::new(
        page.x + PAD,
        page.y + PAD,
        (page.width - 2 * PAD).max(1),
        (page.height - 2 * PAD).max(1),
    );
    let buttons_y = inner.bottom() - ctx.theme.text.len(BUTTON_H);
    let list_area = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        (buttons_y - PAD - inner.y).max(1),
    );
    let (u, inner_100) = (ctx.theme.text, ctx.theme.text.within_rect(inner));
    let lifted = |r: Rect, lift: i32| Rect::new(r.x, r.y, r.width, (r.height - u.len(lift)).max(1));
    let under = |h: i32| {
        let h = ctx.theme.text.len(h) + GAP;
        Rect::new(
            list_area.x,
            list_area.y + h,
            list_area.width,
            (list_area.height - h).max(1),
        )
    };
    let under_row = under(FILTER_H);
    let svc = labels.map(|l| {
        let filter = FilterRow::new(inner_100, &l.filter, &l.failed, ctx);
        let start = row_spans(ctx, inner_100, inner_100.x, shield_lead(t), &svc_buttons(l))[0].0;
        let system = SystemRow::new(inner_100, u.within(buttons_y), start, &l.system, ctx);
        SvcRows {
            list: lifted(under(filter.height), system.lift),
            filter,
            system,
        }
    });
    let net = labels.map(|l| {
        let checks = NetChecks::new(inner_100, u.within(buttons_y), &l.net, ctx);
        NetRows {
            list: lifted(list_area, checks.lift),
            checks,
        }
    });
    let list = match t.page() {
        Page::Performance => None,
        Page::Applications => Some(under_row),
        Page::Services => svc.as_ref().map(|s| s.list),
        Page::Networking => net.as_ref().map(|n| n.list),
        Page::Processes | Page::Users => Some(list_area),
    };
    let perf = (t.page() == Page::Performance).then(|| perf::measured(t, ctx, inner));
    Layout {
        bar,
        tabs,
        page,
        status,
        list,
        list_area,
        apps_list: under_row,
        svc,
        net,
        buttons_y,
        inner,
        perf,
        text: ctx.theme.text,
    }
}

/// The 100% px advance of `s` without its access key marker.
fn advance(ctx: &Ctx, s: &str) -> i32 {
    let (shown, _) = reprisekit::text::split_mnemonic(s);
    let px = ctx.theme.fonts.size_px;
    ctx.theme
        .text
        .design(ctx.text.lang_of(s).measure(&shown, false, px))
}

/// The 100% px a check box labelled `label` takes from its box's left to its label's end.
pub(crate) fn check_w(ctx: &Ctx, label: &str) -> i32 {
    ctx.theme.look.controls_at_100().check_label + advance(ctx, label)
}

/// Where the Services filter row's label, field and failed-only check box sit at the top of
/// `inner` (100% px). The label is [`FILTER_LABEL_W`] wide, or its text's advance and 2 px, so
/// the field 2 px after it keeps the form's text gap clear of the text. When the check box's
/// label would run past `inner`, the field narrows to [`FILTER_MIN_W`]; below that the check box
/// takes its own line under the field, and the field its [`FILTER_W`] again, as `inner` allows.
pub struct FilterRow {
    pub label_w: i32,
    pub field: Rect,
    pub check: (i32, i32),
    /// The 100% px the row takes above the list.
    pub height: i32,
}

impl FilterRow {
    pub fn new(inner: Rect, label: &str, check: &str, ctx: &Ctx) -> FilterRow {
        let label_w = FILTER_LABEL_W.max(advance(ctx, label) + 2);
        let x = inner.x + label_w + 2;
        let check_w = check_w(ctx, check);
        let room = inner.right() - x - FILTER_CHECK_GAP - check_w;
        if room >= FILTER_MIN_W {
            let field = Rect::new(x, inner.y, FILTER_W.min(room), FILTER_H);
            return FilterRow {
                label_w,
                field,
                check: (field.right() + FILTER_CHECK_GAP, inner.y + 4),
                height: FILTER_H,
            };
        }
        let field_w = FILTER_W.min(inner.right() - x).max(1);
        let field = Rect::new(x, inner.y, field_w, FILTER_H);
        FilterRow {
            label_w,
            field,
            check: (
                x.min(inner.right() - check_w).max(inner.x),
                field.bottom() + 4,
            ),
            height: FILTER_H + CHECK_LINE,
        }
    }

    /// The row's items, the field holding `filter`.
    pub fn items(&self, inner: Rect, label: &str, check: &str, filter: &str) -> [Item; 3] {
        [
            Item::label_at(FILTER_LABEL, inner.x, inner.y + 4, self.label_w, label),
            Item::edit(FILTER, self.field, filter, true),
            Item::check(FAILED, self.check.0, self.check.1, check),
        ]
    }
}

/// Where the Services page's system-services check box sits (100% px): beside the buttons at
/// `by`, or, when its label would run into the Start button at `start`, on its own line above
/// them.
pub struct SystemRow {
    pub check: (i32, i32),
    /// How much higher the list ends for the check box's own line.
    pub lift: i32,
}

impl SystemRow {
    pub fn new(inner: Rect, by: i32, start: i32, label: &str, ctx: &Ctx) -> SystemRow {
        if inner.x + check_w(ctx, label) + GAP <= start {
            return SystemRow {
                check: (inner.x, by + 5),
                lift: 0,
            };
        }
        SystemRow {
            check: (inner.x, by - CHECK_LINE),
            lift: CHECK_LINE,
        }
    }
}

/// Where the Networking page's check boxes sit (100% px): each at its [`NET_CHECKS`] place on
/// the buttons' row at `by`, or [`NET_CHECK_GAP`] past the label before it. One that would run
/// past `inner` starts a line under the ones before it, the list ending a line higher for each.
pub struct NetChecks {
    pub at: [(i32, i32); 3],
    /// How much higher the list ends for the lines above the buttons' row.
    pub lift: i32,
}

impl NetChecks {
    pub fn new(inner: Rect, by: i32, labels: &[String; 3], ctx: &Ctx) -> NetChecks {
        let (mut line, mut slot, mut end) = (0, 0, inner.x);
        let mut placed = [(inner.x, 0); 3];
        for (k, label) in labels.iter().enumerate() {
            let w = check_w(ctx, label);
            let mut x = inner.x + NET_CHECKS[slot];
            if slot > 0 {
                x = x.max(end + NET_CHECK_GAP);
                if x + w > inner.right() {
                    (line, slot, x) = (line + 1, 0, inner.x);
                }
            }
            placed[k] = (x, line);
            (slot, end) = (slot + 1, x + w);
        }
        NetChecks {
            at: placed.map(|(x, l)| (x, by + 5 - (line - l) * CHECK_LINE)),
            lift: line * CHECK_LINE,
        }
    }
}

/// The Services page's buttons, Start, Stop and Restart, for [`button_row`].
pub(crate) fn svc_buttons(labels: &RowLabels) -> [(&'static str, i32, String); 3] {
    let [start, stop, restart] = labels.svc_buttons.clone();
    [
        (START, BUTTON_W, start),
        (STOP, BUTTON_W, stop),
        (RESTART, BUTTON_W, restart),
    ]
}

/// The 100% px the Services and Users buttons keep before their labels for the shield: a Standard
/// account's have it on every row, so they stay in place as the selection moves.
fn shield_lead(t: &TaskMgr) -> i32 {
    if t.admin { 0 } else { SHIELD_LEAD }
}

/// Each button's left and width in [`button_row`] (100% px): as wide as its label needs after
/// `lead` and at least its least width, packed along `inner`'s right [`GAP`] apart. When the row
/// would start left of `left`, the widest buttons narrow to one width until it fits.
fn row_spans(
    ctx: &Ctx,
    inner: Rect,
    left: i32,
    lead: i32,
    buttons: &[(&'static str, i32, String)],
) -> Vec<(i32, i32)> {
    let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.text);
    let want: Vec<i32> = (buttons.iter())
        .map(|(_, least, label)| (form::button_need(&ctx.text, label, px, u) + lead).max(*least))
        .collect();
    let room = inner.right() - left - GAP * (want.len() as i32 - 1);
    let width = |cap: i32| want.iter().map(|&w| w.min(cap)).sum::<i32>();
    let mut cap = want.iter().copied().max().unwrap_or(0);
    while cap > 1 && width(cap) > room {
        cap -= 1;
    }
    let mut right = inner.right() + GAP;
    let mut spans: Vec<(i32, i32)> = (want.iter().rev())
        .map(|w| {
            let w = (*w).min(cap);
            right -= GAP + w;
            (right, w)
        })
        .collect();
    spans.reverse();
    spans
}

/// Push buttons at `by` laid out by [`row_spans`], each `(id, least width, label)` with `lead`
/// kept before its label; a button narrowed below its label's need shows the label cut to end in
/// "...".
pub(crate) fn button_row(
    ctx: &Ctx,
    inner: Rect,
    left: i32,
    by: i32,
    lead: i32,
    buttons: &[(&'static str, i32, String)],
) -> Vec<Item> {
    let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.text);
    let spans = row_spans(ctx, inner, left, lead, buttons);
    (buttons.iter().zip(spans))
        .map(|((id, _, label), (x, w))| {
            let shown = form::button_cut(&ctx.text, label, w - lead, px, u);
            let item = Item::button_at(id, x, by, w, &shown, true);
            match shown == *label {
                true => item,
                false => item.named(reprisekit::text::split_mnemonic(label).0),
            }
        })
        .collect()
}

/// The Processes page's row at `by`: the All Users check box at `inner`'s left and End Process
/// along its right, kept clear of the check box's label.
pub(crate) fn processes_row(ctx: &Ctx, inner: Rect, by: i32, all: &str, end: String) -> Vec<Item> {
    let mut items = vec![Item::check(ALL_USERS, inner.x, by + 5, all)];
    let left = inner.x + check_w(ctx, all) + GAP;
    items.extend(button_row(
        ctx,
        inner,
        left,
        by,
        0,
        &[(END_PROCESS, BUTTON_W + 15, end)],
    ));
    items
}

fn build_form(t: &TaskMgr, lay: &Layout, ctx: &Ctx) -> Form {
    let u = lay.text;
    let inner = u.within_rect(lay.inner);
    let by = u.within(lay.buttons_y);
    let items = match t.page() {
        Page::Applications => {
            let mut items = vec![Item::label_at(
                SUMMARY,
                inner.x,
                inner.y + 4,
                inner.width,
                "",
            )];
            items.extend(button_row(
                ctx,
                inner,
                inner.x,
                by,
                0,
                &[
                    (END_PROCESS, BUTTON_W + 15, tr!("apps-end-process")),
                    (END_TASK, BUTTON_W, tr!("end-task")),
                    (SWITCH_TO, BUTTON_W, tr!("switch-to")),
                    (NEW_TASK, BUTTON_W, tr!("new-task")),
                ],
            ));
            items
        }
        Page::Processes => processes_row(ctx, inner, by, &tr!("all-users"), tr!("end-process")),
        Page::Performance => {
            perf::form_items(lay.perf.as_ref().expect("the Performance layout"), u)
        }
        Page::Services => {
            let svc = RowLabels::shown();
            let rows = lay.svc();
            let filter = rows
                .filter
                .items(inner, &svc.filter, &svc.failed, &t.svc.filter);
            let (x, y) = rows.system.check;
            let mut items = Vec::from(filter);
            items.push(Item::check(SYSTEM, x, y, &svc.system));
            items.extend(button_row(
                ctx,
                inner,
                inner.x,
                by,
                shield_lead(t),
                &svc_buttons(&svc),
            ));
            items
        }
        Page::Networking => {
            let labels = RowLabels::shown().net;
            let ids = [HIDE_LISTENING, HIDE_LOOPBACK, GROUP];
            (ids.into_iter().zip(&labels).zip(lay.net().checks.at))
                .map(|((id, label), (x, y))| Item::check(id, x, y, label))
                .collect()
        }
        Page::Users => button_row(
            ctx,
            inner,
            inner.x,
            by,
            shield_lead(t),
            &[
                (DISCONNECT, BUTTON_W, tr!("users-disconnect")),
                (LOG_OFF, BUTTON_W, tr!("users-log-off")),
            ],
        ),
    };
    let mut f = Form::new(items);
    if let Some(perf) = &lay.perf {
        perf::set_view(&mut f, perf);
    }
    f
}

/// Keeps the form on the page and size shown, its buttons live as the selection allows and its
/// figures current.
pub fn follow_form(t: &mut TaskMgr, ctx: &Ctx) {
    if t.refit {
        t.fit_lists(ctx);
    }
    if t.perf.figs_for != *t.perf.selected() {
        t.perf.figs_for = t.perf.selected().clone();
        t.perf.figs = Default::default();
    }
    let lay = layout(t, ctx);
    if let Some(col) = lay.perf.as_ref().and_then(|p| p.column) {
        let top = t.perf.figs.offset().1;
        t.perf.figs.scroll_to(&col.frame, top);
    }
    let key = (t.page(), ctx.size);
    if t.form_for != Some(key) || t.form_perf != lay.perf {
        let mut f = build_form(t, &lay, ctx);
        f.carry(&t.form);
        t.form = f;
        t.form_for = Some(key);
        t.form_perf = lay.perf.clone();
    }
    let app = t.selected_app();
    let (end_task, switch) = (
        app.is_some_and(crate::apptree::Program::may_end_task),
        app.is_some_and(crate::apptree::Program::may_switch_to),
    );
    let own = t.selected_proc().is_some_and(|p| t.may_end(p));
    let summary = t.summary();
    let all = t.all_users;
    let svc = t.selected_service();
    let may = |verb| svc.is_some_and(|s| t.service_may(s, verb));
    let (start, stop, restart) = (
        may(reprisebus::services::Verb::Start),
        may(reprisebus::services::Verb::Stop),
        may(reprisebus::services::Verb::Restart),
    );
    let svc_asks = svc.is_some_and(|s| t.asks_admin(Reach::Service(s.manager)));
    let (system, failed) = (t.svc.system, t.svc.failed_only);
    let session = t.session_allowed();
    let session_asks =
        (t.selected_session()).is_some_and(|r| t.asks_admin(Reach::Session { uid: r.session.uid }));
    let net = t.net.options;
    let f = &mut t.form;
    match key.0 {
        Page::Applications => {
            f.set_enabled(END_TASK, end_task);
            f.set_enabled(SWITCH_TO, switch);
            f.set_enabled(END_PROCESS, own);
            f.set_text(SUMMARY, &summary);
        }
        Page::Processes => {
            f.set_check(ALL_USERS, all);
            f.set_enabled(END_PROCESS, own);
        }
        Page::Performance => {
            for (id, v) in perf::shown(t).values {
                t.form.set_text(id, &v);
            }
        }
        Page::Services => {
            f.set_check(SYSTEM, system);
            f.set_check(FAILED, failed);
            f.set_enabled(START, start);
            f.set_enabled(STOP, stop);
            f.set_enabled(RESTART, restart);
            for id in [START, STOP, RESTART] {
                f.set_shield(id, svc_asks);
            }
        }
        Page::Networking => {
            f.set_check(HIDE_LISTENING, net.hide_listening);
            f.set_check(HIDE_LOOPBACK, net.hide_loopback);
            f.set_check(GROUP, net.group);
        }
        Page::Users => {
            f.set_enabled(DISCONNECT, session.disconnect);
            f.set_enabled(LOG_OFF, session.log_off);
            for id in [DISCONNECT, LOG_OFF] {
                f.set_shield(id, session_asks);
            }
        }
    }
    t.follow_stop(&lay);
}

/// The process count and CPU panels' least widths at 100% text.
const PROCESSES_W: i32 = 110;
const CPU_W: i32 = 110;

/// The panels under every page; the process count is the Processes page's rows, which the
/// label says are the user's own or every user's.
pub(crate) fn status_bar(t: &TaskMgr, ctx: &Ctx) -> StatusBar {
    let s = &t.snap;
    let pct = |used: u64, total: u64| (used * 100).checked_div(total).unwrap_or(0);
    let cpu = (t.cpu.latest().unwrap_or(0.0) * 100.0).round() as u64;
    let processes =
        |shown: &str, count: String| tr!("status-processes", shown = shown, count = count);
    let shown = [
        processes(
            if t.all_users { "all" } else { "own" },
            t.proc_rows.len().to_string(),
        ),
        tr!("status-cpu", percent = cpu.to_string()),
        tr!(
            "status-memory",
            percent = pct(s.mem.used(), s.mem.total).to_string()
        ),
    ];
    let widest = [
        ["own", "all"]
            .map(|shown| processes(shown, "9999".into()))
            .into(),
        vec![tr!("status-cpu", percent = "100")],
        vec![tr!("status-memory", percent = "100")],
    ];
    status_panels(shown, widest, ctx)
}

/// The status bar showing `shown`, the process count, CPU and memory panels. The count and CPU
/// panels widen for their text at its widest (`widest`) in `ctx`'s font; on a window too narrow
/// for those widths and the memory text at its widest clear of the grip, they take their shown
/// text's width.
pub(crate) fn status_panels(shown: [String; 3], widest: [Vec<String>; 3], ctx: &Ctx) -> StatusBar {
    let (px, u, pad) = (
        ctx.theme.fonts.size_px,
        ctx.theme.text,
        statusbar::EXPLORER_TEXT_PAD,
    );
    let fit = |least: i32, texts: &[String]| {
        (texts.iter())
            .map(|text| statusbar::fit_width(&ctx.text, text, px, pad, u))
            .fold(least, i32::max)
    };
    let bar = |processes_w: i32, cpu_w: i32| {
        let widths = [processes_w, cpu_w, 0];
        let panels = (shown.iter().zip(widths)).map(|(text, width)| Panel {
            text: text.clone(),
            width,
            pad,
            icon: None,
        });
        StatusBar {
            panels: panels.collect(),
            grip: true,
            slider: None,
        }
    };
    let wide = bar(fit(PROCESSES_W, &widest[0]), fit(CPU_W, &widest[1]));
    let r = Rect::new(0, 0, ctx.size.0, statusbar::HEIGHT);
    let memory_room = statusbar::layout(&wide, r, u).last().map_or(0, |m| m.width);
    if memory_room >= u.len(fit(0, &widest[2])) + statusbar::GRIP_ROOM {
        return wide;
    }
    bar(fit(0, &shown[..1]), fit(0, &shown[1..2]))
}

pub fn draw(t: &mut TaskMgr, c: &mut Canvas, ctx: &Ctx) {
    follow_form(t, ctx);
    close_moved_tip(t, ctx);
    let t = &*t;
    let lay = layout(t, ctx);
    let px = ctx.theme.fonts.size_px;
    let p = Paint {
        s: 1,
        ..ctx.theme.paint()
    };
    c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
    draw_page(c, &p, lay.page);
    tabstrip::draw(c, &ctx.text, &p, &t.tabs, &lay.tabs, lay.page, true, px);
    if let Some(r) = lay.list {
        c.fill_rect(r, ctx.theme.colors.window);
        match t.page() {
            Page::Applications => t.apps.draw(c, r, ctx),
            Page::Services => t.svc.list.draw(c, r, ctx),
            Page::Users => t.users.list.draw(c, r, ctx),
            Page::Networking => t.net.list.draw(c, r, ctx),
            _ => t.procs.draw(c, r, ctx),
        }
    }
    let cues = ctx.theme.access_keys || t.holder(&lay) == Stop::Form;
    form::draw(c, &ctx.text, &p, &t.form, cues, px);
    if let Some(perf) = &lay.perf {
        perf::draw(t, c, ctx, perf, &p);
    }
    statusbar::draw(c, &ctx.text, &p, &status_bar(t, ctx), lay.status, px);
    t.bar.draw(c, &ctx.text, &ctx.theme, &lay.bar);
    if let Some(m) = &t.popup {
        m.draw(c, ctx);
    }
    if let Some(tip) = t.tip.as_ref().filter(|tip| tip.shown)
        && let Some(row) = t.proc_rows.iter().find(|r| r.pid == tip.rest.on)
        && !row.cmdline.is_empty()
    {
        c.report_tip(reprisekit::raster::ReportedTip {
            text: row.cmdline.clone(),
            at: tip.rest.at,
        });
    }
}

/// Drops the process tip once the row under the pointer holds another process.
fn close_moved_tip(t: &mut TaskMgr, ctx: &Ctx) {
    let Some(tip) = &t.tip else { return };
    let list = layout(t, ctx).list.filter(|_| t.page() == Page::Processes);
    let under = list.and_then(|r| {
        let (x, y) = tip.pointer;
        match t.procs.view.hit(&t.procs.layout(r, ctx), x, y) {
            listview::Hit::Row(i) => t.proc_rows.get(i).map(|p| p.pid),
            _ => None,
        }
    });
    if under != Some(tip.rest.on) {
        t.tip = None;
    }
}

pub fn access(t: &mut TaskMgr, tree: &mut Tree, ctx: &Ctx) {
    follow_form(t, ctx);
    let lay = layout(t, ctx);
    let px = ctx.theme.fonts.size_px;
    let menus = t.bar.access(&lay.bar, tree, ROOT);
    let tabs = tabstrip::access(&t.tabs, &lay.tabs, tree, ROOT, "tabs");
    let mut focus = tabs.get(t.tabs.open).copied();
    if let Some(r) = lay.list {
        let (key, name) = match t.page() {
            Page::Applications => ("programs", tr!("list-applications")),
            Page::Services => ("services", tr!("list-services")),
            Page::Users => ("users", tr!("list-users")),
            Page::Networking => ("connections", tr!("list-networking")),
            _ => ("processes", tr!("list-processes")),
        };
        focus = Some(match t.page() {
            Page::Applications => {
                (t.apps.view).access(&t.apps.layout(r, ctx), tree, ROOT, key, &name)
            }
            Page::Services => {
                (t.svc.list.view).access(&t.svc.list.layout(r, ctx), tree, ROOT, key, &name)
            }
            Page::Users => {
                (t.users.list.view).access(&t.users.list.layout(r, ctx), tree, ROOT, key, &name)
            }
            Page::Networking => {
                (t.net.list.view).access(&t.net.list.layout(r, ctx), tree, ROOT, key, &name)
            }
            _ => (t.procs.view).access(&t.procs.layout(r, ctx), tree, ROOT, key, &name),
        });
    }
    let view = (lay.perf.as_ref()).and_then(|perf| perf::column_access(t, tree, perf));
    let form_focus = t.form.access_in(tree, ROOT, view, &ctx.text, px);
    let mut sensors = None;
    if let Some(perf) = &lay.perf {
        let (sidebar, list) = perf::access(t, tree, ctx, perf, view);
        focus = Some(sidebar);
        sensors = list;
    }
    match t.holder(&lay) {
        Stop::Strip => focus = tabs.get(t.tabs.open).copied(),
        Stop::Form => focus = form_focus,
        Stop::Pane => focus = sensors.or(view),
        Stop::List => {}
    }
    statusbar::access(&status_bar(t, ctx), lay.status, ctx.theme.text, tree, ROOT);
    let popup = t.popup.as_ref().map(|m| m.access(tree, ROOT));
    if let Some(f) = menus.or(popup).or(focus) {
        tree.set_focus(f);
    }
}
