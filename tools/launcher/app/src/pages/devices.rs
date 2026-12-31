//! Devices: every device by pool (pools.rs), Standalone (running) and Offline, or all in a table; search, running only,
//! type and sort. An app file dropped on a row installs it (Hub::dropped). Add a device: its model, version, name.
use super::*;
use gpui_kit::component::{Disableable, Selectable, menu::{DropdownMenu, PopupMenuItem}};
use x86sim_hubapi::Phone;

const KINDS: [(&str, &str); 6] = [("all", "All"), ("iphone", "iPhone"), ("ipad", "iPad"), ("tv", "TV"), ("watch", "Watch"), ("vision", "Vision")];
const SORTS: [(&str, &str); 7] = [("name", "Name"), ("kind", "Device type"), ("newest", "Newest first"), ("oldest", "Oldest first"), ("memory", "Memory"), ("cpu", "CPU"), ("uptime", "Recently started")];
/// what is chosen here is kept for the next time
const KEPT: [&str; 4] = ["dev-kind", "dev-sort", "dev-running", "dev-view"];

fn sorted(mut v: Vec<Phone>, by: &str) -> Vec<Phone> {
    let rank = |p: &Phone| KINDS.iter().position(|k| k.0 == p.kind()).unwrap_or(9);
    let down = |x: Option<f64>| (-x.unwrap_or(0.0) * 1000.0) as i64;
    v.sort_by_key(|p| {
        let first = match by {
            "kind" => rank(p) as i64,
            "newest" => -(p.created as i64),
            "oldest" => p.created as i64,
            "memory" => down(p.memory_mb),
            "cpu" => down(p.cpu_pct),
            "uptime" => p.uptime_ms.map_or(i64::MAX, |u| u as i64),
            _ => 0,
        };
        (first, p.name.to_lowercase())
    });
    v
}

/// A device's state, as the dot before its name
pub(super) fn dot(state: &str, cx: &App) -> Div {
    let t = cx.theme();
    div().size_2().flex_none().rounded_full().bg(match state { "running" => t.success, "failed" => t.danger, "off" | "" => t.border, _ => t.warning })
}

/// What a row says beside a device's name
pub(super) fn badges(p: &Phone) -> Vec<AnyElement> {
    let b = |tone: &str, s: String, about: String| tip(div().id(SharedString::from(format!("{} {s}", p.id))), about).child(badge(tone, s)).into_any_element();
    let pair = |s: String, about: String| tip(h_flex().id(SharedString::from(format!("{} pair", p.id))).gap_1().text_xs(), about).child(icon("arrow-left-right").xsmall()).child(s).into_any_element();
    let mut v = vec![];
    if let Some(pr) = &p.pair {
        v.push(pair(pr.peer_name.clone(), format!("Paired with {}{}", pr.peer_name, if p.pair_pending { " · restart pending" } else { "" })));
    } else if !p.pairs.is_empty() {
        v.push(pair("Inactive".into(), "Paired, not active".into()));
    }
    if p.taken_over {
        v.push(b("info", "Taken over".into(), "Agents can only look at it".into()));
    }
    if p.needs_restart {
        v.push(b("warning", "Restart to apply".into(), "Settings changed: restart to apply".into()));
    }
    if let Some(h) = &p.hold {
        v.push(match h.state.as_str() {
            "parked" => b("warning", "Parked".into(), format!("By {} · Stopped when a boot waits for room", h.holder)),
            "kept" => b("", "Kept".into(), format!("By {} · Never stopped for a boot that waits", h.holder)),
            _ => b("", "Held".into(), format!("By {}", h.holder)),
        });
    }
    if let Some(f) = &p.fetch {
        v.push(b("info", fetching(&json!(f)), String::new()));
    }
    v
}

impl Pages {
    fn power(&self, p: &Phone, what: &'static str) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (hub, p) = (self.hub.clone(), p.clone());
        move |_, window, cx| {
            let _ = hub.update(cx, |h, cx| h.power(&p, what, window, cx));
        }
    }

    pub(super) fn open(&mut self, id: String, window: &mut Window, cx: &mut Cx) {
        let _ = self.hub.update(cx, |h, cx| h.open(id, window, cx));
    }

    /// Open, Start, Stop, its version's download, and the menu
    fn actions(&self, p: &Phone, cx: &mut Cx) -> Div {
        let (owner, control, off) = (self.owner(cx), self.control(cx), p.state == "off");
        let (id, n) = (p.id.clone(), p.name.clone());
        let mut d = h_flex().flex_none().justify_end().gap_1();
        if p.live() {
            d = d.child(act(format!("open {id}"), "Open", "Open its screen").on_click(cx.listener({ let id = id.clone(); move |p, _, window, cx| p.open(id.clone(), window, cx) })));
        }
        if control && off && p.installed {
            d = d.child(act(format!("start {id}"), "Start", format!("Start {n}")).icon(icon("play")).on_click(self.power(p, "start")));
        }
        if owner && off && !p.installed && p.fetch.is_none() && !p.build.is_empty() {
            let (b, o) = (p.build.clone(), p.os.clone());
            d = d.child(act(format!("get {id}"), format!("Get {o}"), "Download its version onto this computer").icon(icon("download")).on_click(cx.listener(move |p, _, window, cx| p.fetch(b.clone(), o.clone(), window, cx))));
        }
        if control && p.live() {
            d = d.child(act(format!("stop {id}"), "Stop", "Shut this device down; its apps and data are kept").icon(icon("square")).on_click(self.power(p, "stop")));
        }
        if !owner {
            return d;
        }
        let (hub, p) = (self.hub.clone(), p.clone());
        d.child(tool(format!("more {id}"), "ellipsis", format!("More for {n}")).xsmall().dropdown_menu(move |menu, _, _| {
            let ask = |label: &'static str, f: fn(Phone, Entity<Hub>, &mut Window, &mut App)| { let (h, p) = (hub.clone(), p.clone()); PopupMenuItem::new(label).on_click(move |_, window, cx| if let Some(h) = h.upgrade() { f(p.clone(), h, window, cx) }) };
            let power = |label: &'static str, what: &'static str| { let (h, p) = (hub.clone(), p.clone()); PopupMenuItem::new(label).on_click(move |_, window, cx| { let _ = h.update(cx, |h, cx| h.power(&p, what, window, cx)); }) };
            let mut m = menu.item(ask("Open", |p, h, window, cx| h.update(cx, |h, cx| h.open(p.id, window, cx))));
            if p.state == "running" {
                m = m.item(power("Restart", "restart")).item(if p.paused { power("Resume", "resume") } else { power("Pause", "pause") });
            }
            m = m.item(ask("Open in own window", |p, h, window, cx| h.update(cx, |h, cx| h.detach(p.id, window, cx))));
            if let Some(h) = &p.hold {
                m = m.separator();
                m = match h.state.as_str() { "held" => m.item(power("Park", "park")), "parked" => m.item(power("Take back", "unpark")), _ => m };
                m = m.item(if h.state == "kept" { power("Stop keeping", "unkeep") } else { power("Keep", "keep") });
            }
            m.separator().item(ask("Rename…", dialogs::rename)).item(ask("Clone…", dialogs::clone).disabled(!off)).item(ask("Erase…", dialogs::erase).disabled(!off)).item(ask("Remove…", dialogs::remove).danger().disabled(!off || p.default))
        }))
    }

    /// Where a device's row is, for a file dropped on it
    pub(super) fn place(&self, id: &str) -> impl IntoElement + use<> {
        let (rows, id) = (self.rows.clone(), id.to_string());
        canvas(move |b, _, _| { rows.borrow_mut().insert(id, b); }, |_, _, _, _| ()).absolute().size_full()
    }

    pub(super) fn named(&self, p: &Phone, cx: &mut Cx) -> Stateful<Div> {
        let id = p.id.clone();
        tip(div().id(SharedString::from(format!("name {id}"))), format!("{} · {} · {}", p.name, p.model, p.os)).text_sm().font_weight(FontWeight::MEDIUM).truncate().cursor_pointer().hover(|d| d.underline()).child(p.name.clone())
            .on_click(cx.listener(move |p, _, window, cx| p.open(id.clone(), window, cx)))
    }

    fn device(&self, p: &Phone, narrow: bool, cx: &mut Cx) -> AnyElement {
        let running = p.state == "running";
        let mut stats = vec![];
        if let Some(m) = p.memory_mb.filter(|m| *m > 0.0 && running) {
            stats.push(mem(m));
        }
        if running {
            stats.push(format!("{}% CPU", p.cpu_pct.unwrap_or(0.0).round()));
        }
        let about = p.gpu.as_ref().map(|g| format!("GPU {}", g.name)).unwrap_or_default();
        let model = muted(format!("{} · {}", p.model, p.os), cx).truncate();
        let name = h_flex().min_w_0().gap_2().child(self.named(p, cx)).children(badges(p));
        h_flex().relative().min_h_11().px_4().py_1p5().gap_3().hover(|d| d.bg(cx.theme().accent.opacity(0.5))).child(self.place(&p.id)).child(dot(&p.shown_state(), cx))
            .child(if narrow { v_flex().flex_1().min_w_0().child(name).child(model) } else { h_flex().flex_1().min_w_0().gap_2p5().child(name).child(model.flex_1().min_w_0()) })
            .when(!narrow && running, |d| d.child(tip(div().id(SharedString::from(format!("stats {}", p.id))), about).flex_none().child(muted(stats.join(" · "), cx))))
            .child(self.actions(p, cx)).into_any_element()
    }

    /// Every device in one table; a pool's keeps to Open (its controls are in the list)
    fn table(&self, shown: &[Phone], pools: &[Value], wide: f32, cx: &mut Cx) -> AnyElement {
        let member = pools::members(pools);
        // the columns there is room for: how wide the page is, the column's width
        let cols: Vec<(&str, f32)> = [("State", 84., 700.), ("Model", 170., 860.), ("OS", 90., 1080.), ("Memory", 72., 860.), ("CPU", 52., 980.), ("Uptime", 84., 1080.)].iter().filter(|c| wide >= c.2).map(|c| (c.0, c.1)).collect();
        let line = h_flex().px_4().gap_3();
        let head = line.py_2().bg(cx.theme().muted).child(muted("Device", cx).flex_1()).children(cols.iter().map(|(c, w)| muted(c.to_string(), cx).w(px(*w)).flex_none())).child(muted("Actions", cx).w(px(148.)).flex_none().text_right());
        let mut rows = vec![head.into_any_element()];
        for p in shown {
            let running = p.state == "running";
            let mut state = p.shown_state();
            if let Some(c) = state.get_mut(..1) {
                c.make_ascii_uppercase();
            }
            let cell = |c: &str| match c {
                "State" => state.clone(),
                "Model" => p.model.clone(),
                "OS" => p.os.clone(),
                "Memory" => p.memory_mb.filter(|m| *m > 0.0).map_or("–".into(), mem),
                "CPU" => if running { format!("{}%", p.cpu_pct.unwrap_or(0.0).round()) } else { "–".into() },
                _ => p.uptime_ms.map_or("–".into(), |ms| span(ms as f64 / 1000.0)),
            };
            let of = member.get(&p.id);
            let actions = if of.is_none() { self.actions(p, cx) } else if p.live() { let id = p.id.clone(); h_flex().child(act(format!("open {id}"), "Open", "Open its screen").on_click(cx.listener(move |p, _, window, cx| p.open(id.clone(), window, cx)))) } else { h_flex() };
            rows.push(h_flex().relative().px_4().py_1p5().gap_3().min_h_10().hover(|d| d.bg(cx.theme().accent.opacity(0.5))).child(self.place(&p.id))
                .child(h_flex().flex_1().min_w_0().gap_2().child(dot(&p.shown_state(), cx)).child(self.named(p, cx)).children(of.map(|(pool, _)| badge("", pool.clone()))).children(badges(p)))
                .children(cols.iter().map(|(c, w)| muted(cell(c), cx).w(px(*w)).flex_none().truncate()))
                .child(actions.w(px(148.)).flex_none().justify_end()).into_any_element());
        }
        section("", vec![], rows, cx)
    }

    /// A choice of this page, kept
    fn keep(&mut self, k: &str, v: &str, cx: &mut Cx) {
        self.choose(k, v, cx);
        crate::host::set_pref("devices", json!(KEPT.iter().map(|k| (k.to_string(), self.pick_of(k))).collect::<HashMap<_, _>>()));
    }

    pub(super) fn devices(&mut self, window: &mut Window, cx: &mut Cx) -> (Vec<AnyElement>, Vec<AnyElement>) {
        if self.chosen.is_empty() {
            let was = crate::host::pref("devices");
            self.chosen = KEPT.iter().map(|k| (k.to_string(), text(&was[*k]))).collect();
        }
        let (owner, control) = (self.owner(cx), self.control(cx));
        let wide = f32::from(window.viewport_size().width);
        let narrow = wide < 760.;
        let Some((phones, loaded)) = self.hub.upgrade().map(|h| { let h = h.read(cx); (h.phones.clone(), h.loaded) }) else { return Default::default() };
        let pools_read = self.val("/api/hub/pools");
        let pools: &[Value] = if owner { all(&pools_read) } else { &[] };
        let search = self.field("dev-q", "Search devices…", "", window, cx);
        let (q, only) = (self.typed("dev-q", cx).to_lowercase(), self.is("dev-running"));
        let found: Vec<Phone> = phones.iter().filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.model.to_lowercase().contains(&q)).cloned().collect();
        let on = found.iter().filter(|p| p.state != "off").count();
        let found: Vec<Phone> = found.into_iter().filter(|p| !only || p.state != "off").collect();
        let count = |k: &str| found.iter().filter(|p| k == "all" || p.kind() == k).count();
        let mut kind = self.pick_of("dev-kind");
        if kind.is_empty() || count(&kind) == 0 {
            kind = "all".into();
        }
        let sort = Some(self.pick_of("dev-sort")).filter(|s| !s.is_empty()).unwrap_or("name".into());
        let table = self.pick_of("dev-view") == "table";
        let shown = sorted(found.iter().filter(|p| kind == "all" || p.kind() == kind).cloned().collect(), &sort);
        let filtering = !q.is_empty() || kind != "all" || only;

        let add = |id: &'static str, cx: &mut Cx| main(id, "plus", "Add device").tooltip("Add an iPhone, iPad, Apple TV, Apple Watch or Vision Pro").on_click(cx.listener(|p, _, window, cx| Pages::dialog(Route::Add, "Add a device", 560., p.hub.clone(), window, cx)));
        let mut top = vec![];
        if control && !narrow {
            top.extend(self.limits_line(cx));
        }
        if owner {
            top.push(add("add", cx).into_any_element());
        }
        let mut body: Vec<AnyElement> = vec![];
        // versions some devices need and this computer hasn't got
        let mut missing: Vec<(String, String, usize)> = vec![];
        for p in phones.iter().filter(|p| owner && !p.installed && p.fetch.is_none() && !p.build.is_empty()) {
            match missing.iter_mut().find(|m| m.0 == p.build) {
                Some(m) => m.2 += 1,
                None => missing.push((p.build.clone(), format!("{} ({})", p.os, p.build), 1)),
            }
        }
        let rows: Vec<AnyElement> = missing.into_iter().map(|(b, os, n)| {
            let id = format!("missing {b}");
            h_flex().px_4().py_1p5().gap_3().text_sm().child(icon("triangle-exclamation-point").small().text_color(cx.theme().warning)).child(div().flex_1().min_w_0().child(format!("{os} is missing · {} it", if n == 1 { "1 device needs".into() } else { format!("{n} devices need") })))
                .child(act(id, "Download", "").icon(icon("download")).on_click(cx.listener(move |p, _, window, cx| p.fetch(b.clone(), os.clone(), window, cx)))).into_any_element()
        }).collect();
        if !rows.is_empty() {
            body.push(section("", vec![], rows, cx));
        }
        if !phones.is_empty() {
            let kinds: Vec<(&str, String)> = KINDS.iter().filter(|(k, _)| *k == "all" || count(k) > 0).map(|(k, l)| (*k, format!("{l} {}", count(k)))).collect();
            let kinds: Vec<(&str, &str)> = kinds.iter().map(|(k, l)| (*k, l.as_str())).collect();
            let keep = |k: &'static str| self.on(cx, move |p, v, _, cx| p.keep(k, v, cx));
            let of_kind = if narrow { pick("dev-kind", kinds.iter().map(|(k, l)| (k.to_string(), l.to_string())).collect(), &kind, "", false, keep("dev-kind")) } else { seg("dev-kind", &kinds, &kind, false, keep("dev-kind")).into_any_element() };
            let sorts = SORTS.iter().map(|(v, l)| (v.to_string(), format!("Sort: {l}"))).collect();
            let (sorts, view) = (pick("dev-sort", sorts, &sort, "", false, keep("dev-sort")), seg("dev-view", &[("list", "List"), ("table", "Table")], if table { "table" } else { "list" }, false, keep("dev-view")));
            body.push(h_flex().flex_wrap().gap_2().child(div().when_else(narrow, |d| d.w_full(), |d| d.w(px(180.))).child(text_input(&search).prefix(icon("search").xsmall())))
                .child(Button::new("dev-running").small().outline().label(format!("Running {on}")).selected(only).tooltip("Show only running devices").on_click(cx.listener(move |p, _, _, cx| p.keep("dev-running", if only { "" } else { "1" }, cx))))
                .child(of_kind).when(!narrow, |d| d.child(div().flex_1())).child(sorts).child(view).into_any_element());
        }
        if !loaded {
            body.push(plain("Reading…", cx));
        } else if phones.is_empty() {
            body.push(section("", vec![], vec![v_flex().items_center().gap_3().py_12().child(muted("No devices", cx)).when(owner, |d| d.child(add("add-first", cx))).into_any_element()], cx));
        } else if shown.is_empty() {
            body.push(v_flex().items_center().gap_2().py_12().child(icon("search")).child(muted("No matches", cx)).into_any_element());
        }
        if control {
            body.extend(self.waiting(cx));
        }
        if table {
            if !shown.is_empty() {
                body.push(self.table(&shown, pools, wide, cx));
            }
            return (top, body);
        }
        body.extend(self.pool_groups(pools, &shown, filtering, cx));
        let member = pools::members(pools);
        let (on, off): (Vec<&Phone>, Vec<&Phone>) = shown.iter().filter(|p| !member.contains_key(&p.id)).partition(|p| p.state != "off");
        for (title, list) in [(if owner { "Standalone" } else { "Running" }, on), ("Offline", off)] {
            if !list.is_empty() {
                let rows = list.iter().map(|p| self.device(p, narrow, cx)).collect();
                body.push(section(&format!("{title} · {}", list.len()), vec![], rows, cx));
            }
        }
        (top, body)
    }

    // ---- Add a device

    /// The model picked (the first until then), and the newest version here that takes it
    fn picked(&self) -> (Value, String) {
        let v = self.val("/api/hub/models");
        let list = all(&v);
        let m = list.iter().find(|m| m["name"] == self.pick_of("model").as_str()).or(list.first()).cloned().unwrap_or_default();
        // (one made for the model first: the iPhone Duo's own build)
        let fits: Vec<&Value> = all(&m["runtimes"]).iter().filter(|r| r["present"] == true && r["fits"] == true).collect();
        let want = self.pick_of("version");
        let root = fits.iter().find(|r| r["root"] == want.as_str()).or(fits.iter().find(|r| r["preferred"] == true)).or(fits.last()).map(|r| text(&r["root"])).unwrap_or_default();
        (m, root)
    }

    pub(super) fn add(&mut self, window: &mut Window, cx: &mut Cx) {
        let (m, root) = self.picked();
        if root.is_empty() || self.sending("/api/hub/devices") {
            return;
        }
        self.send("/api/hub/devices", json!({"model": m["name"], "runtime": root, "name": self.typed("add-name", cx)}), window, cx, |p, r, window, cx| {
            toast(format!("{} added", r["name"].as_str().unwrap_or("Device")), window, cx);
            window.close_dialog(cx);
            let _ = p.hub.update(cx, |h, _| h.want = r["id"].as_str().map(String::from));
        });
    }

    pub(super) fn adding(&mut self, window: &mut Window, cx: &mut Cx) -> Vec<AnyElement> {
        let v = self.val("/api/hub/models");
        if v.is_null() {
            return vec![plain("Reading…", cx)];
        }
        let list = all(&v);
        let (m, root) = self.picked();
        let search = self.field("model-q", "Search models", "", window, cx);
        let (q, fam) = (self.typed("model-q", cx).to_lowercase(), Some(self.pick_of("family")).filter(|f| !f.is_empty()).unwrap_or("all".into()));
        let chosen = text(&m["name"]);
        let pick_family = self.on(cx, |p, f, _, cx| {
            // the picked model is not in the family now shown: the family's first is
            let v = p.val("/api/hub/models");
            if f != "all" && family(&p.picked().0) != f && let Some(x) = all(&v).iter().find(|x| family(x) == f) {
                p.choose("model", text(&x["name"]), cx);
            }
            p.choose("family", f, cx)
        });
        let mut models = v_flex().id("models").h(px(260.)).overflow_y_scroll().rounded_md().border_1().border_color(cx.theme().border);
        let mut any = false;
        for (k, _, title) in FAMILIES {
            let of: Vec<&Value> = list.iter().filter(|x| family(x) == k && (fam == "all" || fam == k) && (q.is_empty() || [&x["name"], &x["id"]].iter().any(|n| text(n).to_lowercase().contains(&q)))).collect();
            if of.is_empty() {
                continue;
            }
            any = true;
            models = models.child(muted(title, cx).px_3().py_1p5().bg(cx.theme().muted).font_weight(FontWeight::MEDIUM)).children(of.into_iter().map(|x| {
                let name = text(&x["name"]);
                let ready = all(&x["runtimes"]).iter().any(|r| r["present"] == true && r["fits"] == true);
                let on = name == chosen;
                h_flex().id(SharedString::from(format!("model {name}"))).px_3().py_1p5().gap_2().text_sm().cursor_pointer().when(on, |d| d.bg(cx.theme().accent).font_weight(FontWeight::MEDIUM)).hover(|d| d.bg(cx.theme().accent))
                    .child(icon(if on { "circle-check" } else { "circle" }).xsmall()).child(div().flex_1().min_w_0().truncate().child(name.clone())).when(!ready, |d| d.child(muted("Not downloaded", cx)))
                    .on_click(cx.listener(move |p, _, _, cx| p.choose("model", name.clone(), cx)))
            }));
        }
        if !any {
            models = models.child(plain("No model matches", cx));
        }
        let mut families = vec![("all", "All")];
        families.extend(FAMILIES.iter().map(|(k, l, _)| (*k, *l)));
        let version = field(&format!("{} version", m["platform_name"].as_str().unwrap_or("iOS")), "", self.version(&m, &root, cx));
        let name = self.field("add-name", "Optional", "", window, cx);
        let busy = self.sending("/api/hub/devices");
        vec![
            v_flex().gap_2().child(text_input(&search).prefix(icon("search").xsmall())).child(seg("family", &families, &fam, false, pick_family)).child(models).into_any_element(),
            version.into_any_element(),
            div().when(m["retail"] == true && m["download"].is_null(), |d| d.child(muted("Experimental: Apple's own firmware, run by iDroid's ikernel. A new device's first start takes a few minutes.", cx))).into_any_element(),
            field("Name", "", text_input(&name)).into_any_element(),
            h_flex().justify_end().gap_2().child(Button::new("add-no").small().outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                .child(main("add-go", "plus", if busy { "Setting it up…" } else { "Add device" }).tooltip(if root.is_empty() { "Pick an installed version first" } else { "First start takes a few minutes" }).disabled(root.is_empty() || busy).on_click(cx.listener(|p, _, window, cx| p.add(window, cx)))).into_any_element(),
        ]
    }

    /// The versions here that take the model, or the download of one
    fn version(&self, m: &Value, root: &str, cx: &mut Cx) -> AnyElement {
        if !root.is_empty() {
            let items = all(&m["runtimes"]).iter().filter(|r| r["present"] == true && r["fits"] == true).map(|r| (text(&r["root"]), text(&r["label"]))).collect();
            return pick("version", items, root, "", false, self.chooses("version", cx));
        }
        let d = &m["download"];
        if d.is_null() {
            return h_flex().gap_3().child(muted("Not downloaded", cx).flex_1()).child(button("add-versions", "download", "Versions").on_click(cx.listener(|p, _, window, cx| { window.close_dialog(cx); p.go(Route::Versions, window, cx) }))).into_any_element();
        }
        let (build, label, note) = (text(&d["build"]), text(&d["label"]), text(&d["note"]));
        if d["fetch"].is_object() {
            return self.progress(&d["fetch"], build, cx);
        }
        v_flex().gap_1p5().child(h_flex().gap_3().child(muted("Not downloaded", cx).flex_1()).child(button("add-get", "download", format!("Download {label}")).on_click(cx.listener(move |p, _, window, cx| p.fetch(build.clone(), label.clone(), window, cx)))))
            .when(!note.is_empty(), |v| v.child(muted(note, cx)))
            .children(d["error"].as_str().map(|e| wrong(format!("The last download failed: {e}"), cx))).into_any_element()
    }
}

/// A model's family, as the picker groups and filters them
fn family(x: &Value) -> &'static str {
    match x["platform"].as_str() {
        _ if x["retail"] == true => "retail",
        Some("tvos") => "tv",
        Some("watchos") => "watch",
        Some("xros") => "vision",
        _ if text(&x["name"]).starts_with("iPad") => "ipad",
        _ => "iphone",
    }
}

const FAMILIES: [(&str, &str, &str); 6] = [("iphone", "iPhone", "iPhone"), ("ipad", "iPad", "iPad"), ("tv", "TV", "Apple TV"), ("watch", "Watch", "Apple Watch"), ("vision", "Vision", "Apple Vision Pro"), ("retail", "Retail", "Apple's firmware (retail, experimental)")];
