//! The device page's side panel: the overview, then folds that remember whether they are open. Server: share/device.rs
//! (detail, logs, features, GPU, simulate), axapi.rs, netapi.rs, inspect.rs, hub/mod.rs (Advanced, install), server.rs
//! (pairing).
use crate::assets::icon;
use crate::screen::{AxBox, Screen};
use crate::{Hub, host, net, ui::*};
use gpui_kit::component::{ActiveTheme, Disableable, Selectable, Sizable, button::{Button, ButtonVariants}, checkbox::Checkbox, h_flex, input::{Input, InputEvent, InputState, Textarea, TextareaState}, slider::{Slider, SliderEvent, SliderState}, switch::Switch, v_flex};
use gpui_kit::{prelude::*, *};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::time::Duration;
use web_time::Instant;
use x86sim_hubapi::Phone;

const SIZES: [(&str, &str); 7] = [("extra-small", "XS"), ("small", "S"), ("medium", "M"), ("large", "L"), ("extra-large", "XL"), ("extra-extra-large", "2XL"), ("extra-extra-extra-large", "3XL")];
const GROUPS: [&str; 5] = ["System", "Translator", "Boot", "Graphics", "Memory"];
/// A device's own limits (core limits.rs): the setting, its name, what it does
const LIMITS: [(&str, &str, &str); 5] = [
    ("mem_max", "Memory", "MemoryMax of the device's scope, e.g. 6G · Empty: the host default"),
    ("cpu_quota", "CPU", "CPUQuota, e.g. 400% = four cores · Empty: the host default"),
    ("cpu_weight", "CPU weight", "CPUWeight (desktop apps: 100) · Empty: the host default"),
    ("io_max", "Disk", "Read and write bytes/s, e.g. 40M · Empty: the host default"),
    ("io_iops", "Disk reads/s", "IOReadIOPSMax · Empty: the host default"),
];
const LOG_ROW: f32 = 18.0;

#[derive(Clone)]
struct Line {
    n: u64,
    source: SharedString,
    text: SharedString,
}

impl Line {
    fn whole(&self) -> String {
        format!("{}: {}", self.source, self.text)
    }
}

pub struct Panels {
    id: String,
    hub: WeakEntity<Hub>,
    screen: Entity<Screen>,
    open: HashSet<String>,
    /// what the hub answered, by the name it has under the device's path
    data: HashMap<&'static str, Value>,
    /// requests on their way, by name
    busy: HashSet<&'static str>,
    /// what is chosen in a menu but not sent yet
    chosen: HashMap<&'static str, String>,
    inputs: HashMap<&'static str, Entity<InputState>>,
    route: Entity<TextareaState>,
    volume: Entity<SliderState>,
    hinge: Entity<SliderState>,
    /// the hinge was moved here just now: what the device says of it waits
    hinged: Option<Instant>,
    // the logs
    lines: VecDeque<Line>,
    last: u64,
    paused: bool,
    picked: Option<(u64, u64)>,
    scroll: UniformListScrollHandle,
    // the network
    requests: Vec<Value>,
    since: f64,
    request: Option<Value>,
    // the Accessibility Inspector
    ax_all: bool,
    ax_type: bool,
    ax_sel: Option<Value>,
    ax_hover: Option<Value>,
    ax_mark: Option<Value>,
    ax_said: String,
    fps: (u32, Instant, f32),
}

type Cx<'a> = Context<'a, Panels>;

impl Panels {
    pub fn new(id: String, hub: WeakEntity<Hub>, screen: Entity<Screen>, window: &mut Window, cx: &mut Cx) -> Panels {
        let open = match host::pref("folds") {
            Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
            _ => HashSet::from(["remote", "hinge", "pair"].map(String::from)),
        };
        let v = screen.read(cx).volume;
        let volume = cx.new(|_| SliderState::new().min(0.0).max(1.0).step(0.05).default_value(v));
        let hinge = cx.new(|_| SliderState::new().min(0.0).max(180.0).step(1.0).default_value(180.0));
        cx.subscribe(&volume, |p, _, e: &SliderEvent, cx| {
            let (SliderEvent::Change(v) | SliderEvent::Release(v)) = e;
            let v = v.end();
            p.screen.update(cx, |s, _| s.set_volume(v));
        })
        .detach();
        cx.subscribe(&hinge, |p, _, e: &SliderEvent, cx| {
            let (v, done) = match e { SliderEvent::Change(v) => (v.end(), false), SliderEvent::Release(v) => (v.end(), true) };
            if done || p.hinged.is_none_or(|t| t.elapsed() > Duration::from_millis(40)) {
                p.hinged = Some(Instant::now());
                p.screen.read(cx).hinge(v);
            }
            cx.notify();
        })
        .detach();
        cx.observe_in(&screen, window, |p, s, window, cx| {
            // the device moved its hinge itself (a pose, an agent): follow
            if p.hinged.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) && let Some(d) = s.read(cx).state["hinge"].as_f64() {
                p.hinge.update(cx, |h, cx| if (h.value().end() - d as f32).abs() > 0.5 { h.set_value(d as f32, window, cx) });
            }
            if let Some((x, y, click)) = s.update(cx, |s, _| s.ax_at.take()) {
                p.ax_point(x, y, click, cx);
            }
            cx.notify();
        })
        .detach();
        let mut inputs = HashMap::new();
        for (k, hint) in [("log-q", "Filter text or process"), ("net-q", "Filter"), ("place", "30.0444, 31.2357"), ("speed", "20"), ("mem_max", "No cap"), ("extra_env", "KEY=value …"), ("app", "/path/to/App.app"), ("l:mem_max", "none"), ("l:cpu_quota", "none"), ("l:cpu_weight", "none"), ("l:io_max", "none"), ("l:io_iops", "none")] {
            let i = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            cx.subscribe_in(&i, window, move |p, _, e: &InputEvent, window, cx| match (k, e) {
                ("log-q", InputEvent::Change) => p.log_again(cx),
                ("net-q", InputEvent::Change) => p.net_again(cx),
                ("place", InputEvent::PressEnter { .. }) => p.set_place(window, cx),
                ("app", InputEvent::PressEnter { .. }) => p.install_path(window, cx),
                ("mem_max" | "extra_env", InputEvent::PressEnter { .. } | InputEvent::Blur) => p.save_setting(k, window, cx),
                (_, InputEvent::Change) => cx.notify(),
                _ => {}
            })
            .detach();
            inputs.insert(k, i);
        }
        cx.spawn_in(window, async move |this, cx| {
            for n in 0u64.. {
                if this.update_in(cx, |p: &mut Panels, window, cx| p.tick(n, window, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
        let route = cx.new(|cx| TextareaState::new(window, cx).placeholder("30.0444, 31.2357\n30.0561, 31.2394"));
        let mut p = Panels { id, hub, screen, open, data: HashMap::new(), busy: HashSet::new(), chosen: HashMap::new(), inputs, route, volume, hinge, hinged: None, lines: VecDeque::new(), last: 0, paused: false, picked: None, scroll: UniformListScrollHandle::new(), requests: vec![], since: 0.0, request: None, ax_all: false, ax_type: false, ax_sel: None, ax_hover: None, ax_mark: None, ax_said: String::new(), fps: (0, Instant::now(), 0.0) };
        for f in p.open.clone() {
            p.opened(&f, window, cx);
        }
        p.load("features", window, cx);
        p.load("gpu", window, cx);
        p
    }

    // ---- the hub

    fn path(&self, what: &str) -> String {
        format!("/api/phones/{}/{what}", net::enc(&self.id))
    }

    fn get(&self, k: &str) -> &Value {
        self.data.get(k).unwrap_or(&Value::Null)
    }

    /// Reads the device's `what`
    fn load(&mut self, what: &'static str, window: &mut Window, cx: &mut Cx) {
        let t = net::request(self.path(what), None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update_in(cx, |p, window, cx| {
                match r {
                    Ok(v) => p.took(what, v, window, cx),
                    Err(e) if what != "detail" => failed(e, window, cx),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Posts `body` to the device's `what`; its answer is `what` from then on. `said` is told when it is done
    fn post(&mut self, what: &'static str, body: Value, said: impl Into<SharedString>, window: &mut Window, cx: &mut Cx) {
        let said: SharedString = said.into();
        self.send(what, what, body, window, cx, move |p, v, window, cx| {
            if v.is_object() && matches!(what, "features" | "gpu" | "simulate" | "location") {
                p.took(what, v, window, cx);
            }
            if !said.is_empty() {
                toast(said.clone(), window, cx);
            }
        });
    }

    fn send(&mut self, name: &'static str, path: &str, body: Value, window: &mut Window, cx: &mut Cx, done: impl FnOnce(&mut Panels, Value, &mut Window, &mut Cx) + 'static) {
        self.busy.insert(name);
        let t = net::request(self.path(path), Some(body), cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update_in(cx, |p, window, cx| {
                p.busy.remove(name);
                match r { Ok(v) => done(p, v, window, cx), Err(e) => failed(e, window, cx) }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn took(&mut self, what: &'static str, v: Value, window: &mut Window, cx: &mut Cx) {
        if what == "settings" {
            for k in ["mem_max", "extra_env"] {
                self.fill(k, text(&v["settings"][k]), window, cx);
            }
        }
        if what == "limits" {
            for (k, input) in [("mem_max", "l:mem_max"), ("cpu_quota", "l:cpu_quota"), ("cpu_weight", "l:cpu_weight"), ("io_max", "l:io_max"), ("io_iops", "l:io_iops")] {
                self.fill(input, text(&v[k]), window, cx);
                let d = text(&v["defaults"][k]);
                self.inputs[input].update(cx, |i, cx| i.set_placeholder(if d.is_empty() { "none".to_string() } else { d }, window, cx));
            }
        }
        self.data.insert(what, v);
    }

    fn typed(&self, k: &str, cx: &App) -> String {
        self.inputs[k].read(cx).value().trim().to_string()
    }

    fn fill(&self, k: &str, v: String, window: &mut Window, cx: &mut Cx) {
        self.inputs[k].update(cx, |i, cx| i.set_value(v, window, cx));
    }

    fn tick(&mut self, n: u64, window: &mut Window, cx: &mut Cx) {
        if n % 3 == 0 {
            self.load("detail", window, cx);
        }
        let count = self.screen.read(cx).frames();
        let dt = self.fps.1.elapsed().as_secs_f32().max(0.1);
        self.fps = (count, Instant::now(), count.wrapping_sub(self.fps.0) as f32 / dt);
        if self.open.contains("logs") && !self.paused {
            self.read_logs(window, cx);
        }
        if self.open.contains("network") && n % 2 == 0 {
            self.read_net(window, cx);
        }
        if self.screen.read(cx).ax_live && n % 3 == 0 {
            self.read_ax(window, cx);
        }
        if self.open.contains("perf") || self.open.contains("av") {
            cx.notify();
        }
    }

    fn toggle(&mut self, id: &str, window: &mut Window, cx: &mut Cx) {
        if !self.open.remove(id) {
            self.open.insert(id.to_string());
            self.opened(id, window, cx);
        }
        host::set_pref("folds", self.open.iter().cloned().collect());
        cx.notify();
    }

    /// What a fold shows is read when it opens
    fn opened(&mut self, id: &str, window: &mut Window, cx: &mut Cx) {
        match id {
            "features" => self.load("features", window, cx),
            "gpu" => self.load("gpu", window, cx),
            "simulate" => self.load("simulate", window, cx),
            "location" => self.load("location", window, cx),
            "limits" => self.load("limits", window, cx),
            "adv" => self.load("settings", window, cx),
            "network" => self.load("net/apps", window, cx),
            "share" => self.reach(cx),
            _ => {}
        }
    }

    fn restart(&mut self, window: &mut Window, cx: &mut Cx) {
        self.post("restart", json!({}), "Restarting…", window, cx);
    }

    // ---- pieces

    fn fold(&self, id: &'static str, title: &str, summary: impl Into<SharedString>, cx: &mut Cx, body: impl FnOnce(&Self, &mut Cx) -> AnyElement) -> AnyElement {
        let open = self.open.contains(id);
        let summary: SharedString = summary.into();
        v_flex().w_full().border_b_1().border_color(cx.theme().border)
            .child(h_flex().id(SharedString::from(format!("fold-{id}"))).h_10().px_4().gap_2().cursor_pointer().hover(|d| d.bg(cx.theme().accent))
                .child(icon(if open { "chevron-down" } else { "chevron-right" }).xsmall())
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).flex_none().child(title.to_string()))
                .child(div().flex_1().min_w_0().truncate().text_right().text_xs().text_color(cx.theme().muted_foreground).child(summary))
                .on_click(cx.listener(move |p, _, window, cx| p.toggle(id, window, cx))))
            .when(open, |d| d.child(v_flex().px_4().pb_4().pt_1().gap_3().child(body(self, cx))))
            .into_any_element()
    }

    fn group(&self, title: &str, folds: Vec<AnyElement>, cx: &App) -> Vec<AnyElement> {
        if folds.is_empty() {
            return folds;
        }
        std::iter::once(muted(title.to_string(), cx).px_4().pt_5().pb_1().font_weight(FontWeight::MEDIUM).into_any_element()).chain(folds).collect()
    }

    fn restart_line(&self, v: &Value, cx: &mut Cx) -> Option<Div> {
        (v["needs_restart"] == true && v["running"] == true).then(|| {
            h_flex().gap_2().px_3().py_2().rounded_md().border_1().border_color(cx.theme().warning).text_sm().child(div().flex_1().child("Restart to apply")).child(act("restart-now", "Restart now", "").on_click(cx.listener(|p, _, window, cx| p.restart(window, cx))))
        })
    }

    fn input(&self, k: &'static str) -> Input {
        Input::new(&self.inputs[k]).small()
    }

    // ---- overview

    fn overview(&self, cx: &App) -> Div {
        let d = self.get("detail");
        let on = !d.is_null() && d["phase"] != "Off";
        let mut f: Vec<Div> = vec![];
        if on {
            f.push(kv("Memory", if num(&d["memory_mb"]) > 0.0 { mem(num(&d["memory_mb"])) } else { "–".into() }, "", cx));
            f.push(kv("CPU", d["cpu_pct"].as_f64().map_or("–".into(), |c| format!("{}%", c.round())), "", cx));
            f.push(kv("Up for", d["uptime_ms"].as_f64().map_or("–".into(), |m| span(m / 1000.0)), "", cx));
            let g = &d["gpu"];
            if g.is_object() {
                let users = num(&g["users"]);
                let line = [mem(num(&g["memory_mb"])), text(&g["short"]), if users > 1.0 { format!("{users} devices") } else { String::new() }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                f.push(kv("GPU helper", line, &format!("{} {}\nmtlvk runs every Metal call on Vulkan. It is not in this device's memory.", text(&g["name"]), text(&g["driver"])), cx));
            }
        }
        if let [w, h] = all(&d["screen"]) {
            f.push(kv("Screen", format!("{w} × {h} pixels"), "", cx));
        }
        if on && d["processes"].is_number() {
            f.push(kv("Processes", text(&d["processes"]), "", cx));
        }
        let b = &d["gpu"]["buffers"];
        if on && b.is_object() {
            let (sh, ud) = (num(&b["shared"]), num(&b["udmabuf"]));
            let word = match (b["copying"] == true, sh + ud > 0.0, ud > 0.0) { (true, true, _) => "Partly copied", (true, ..) => "Copied", (_, _, true) => "Shared · udmabuf", _ => "Shared" };
            f.push(kv("Buffers", word, &format!("{} · shared {sh} · udmabuf {ud} · copied {}", text(&b["summary"]), b["copied"]), cx));
        }
        v_flex().p_4().gap_1p5().border_b_1().border_color(cx.theme().border).children(f)
    }

    // ---- Siri Remote: the clickpad, held like keys

    fn remote(&self, cx: &mut Cx) -> AnyElement {
        let off = !self.screen.read(cx).running();
        let key = |u: u32, i: &str, l: &'static str, cx: &App| {
            let s = self.screen.clone();
            hold(format!("remote-{l}"), i, l, off, cx, move |d, cx| s.update(cx, |s, _| s.press_key(u, d))).size_10().border_1().border_color(cx.theme().border)
        };
        v_flex().gap_1p5().w(px(132.)).items_center()
            .child(key(0x52, "chevron-up", "Up", cx))
            .child(h_flex().gap_1p5().child(key(0x50, "chevron-left", "Left", cx)).child(key(0x28, "circle", "Select", cx)).child(key(0x4f, "chevron-right", "Right", cx)))
            .child(key(0x51, "chevron-down", "Down", cx))
            .into_any_element()
    }

    // ---- the hinge of a two-screen phone

    fn hinge_body(&self, cx: &mut Cx) -> AnyElement {
        let s = self.screen.read(cx);
        let (c, turned) = (self.hinge.read(cx).value().end(), s.state["orientation"].as_str().map(String::from));
        let word = if c < 10.0 { "closed" } else if c < 85.0 { "half open" } else if c < 170.0 { "open" } else { "flat" };
        let poses: Vec<Value> = all(&s.hello["poses"]).to_vec();
        v_flex().gap_3()
            .child(h_flex().gap_3().child(Slider::new(&self.hinge).flex_1()).child(tip(div().id("hinge-now").w(px(104.)).text_xs(), "85°: the inner screen takes over above this, the outer one below").child(format!("{}° · {word}", c.round()))))
            .child(h_flex().flex_wrap().gap_1p5().children(poses.into_iter().map(|ps| {
                let (a, o, key) = (num(&ps["angle"]) as f32, ps["orientation"].as_str().map(String::from), text(&ps["key"]));
                let on = (c - a).abs() < 1.0 && (o.is_none() || turned.is_none() || o == turned);
                act(format!("pose-{key}"), text(&ps["label"]), "").selected(on).on_click(cx.listener(move |p, _, window, cx| {
                    p.hinged = Some(Instant::now());
                    p.hinge.update(cx, |h, cx| h.set_value(a, window, cx));
                    p.screen.read(cx).pose(&key, a, o.as_deref().unwrap_or(""));
                }))
            })).when(s.view3d, |d| d.child(act("view-reset", "Reset the view", "").on_click(cx.listener(|p, _, _, cx| p.screen.read(cx).reset_view())))))
            .into_any_element()
    }

    // ---- Logs: a live tail, filtered by text or process and by group

    fn log_again(&mut self, cx: &mut Cx) {
        (self.last, self.picked) = (0, None);
        self.lines.clear();
        cx.notify();
    }

    fn log_group(&self) -> String {
        self.chosen.get("log-group").cloned().unwrap_or_default()
    }

    fn read_logs(&mut self, window: &mut Window, cx: &mut Cx) {
        if !self.busy.insert("logs") {
            return;
        }
        let asked = (self.last, self.log_group(), self.typed("log-q", cx));
        let t = net::request(self.path(&format!("logs?after={}&group={}&q={}", asked.0, net::enc(&asked.1), net::enc(&asked.2))), None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update(cx, |p, cx| {
                p.busy.remove("logs");
                let Ok(r) = r else { return };
                // the filter changed meanwhile
                if asked != (p.last, p.log_group(), p.typed("log-q", cx)) {
                    return;
                }
                let n = r["last"].as_u64().unwrap_or(0);
                // a restart numbers its lines from 1 again
                if n < p.last {
                    return p.log_again(cx);
                }
                p.last = n;
                let new = all(&r["lines"]);
                if !new.is_empty() {
                    let end = p.scroll.0.borrow().base_handle.clone();
                    let stick = end.offset().y - px(40.) <= -end.max_offset().y;
                    p.lines.extend(new.iter().map(|l| Line { n: l["n"].as_u64().unwrap_or(0), source: text(&l["source"]).into(), text: text(&l["text"]).replace('\n', " ").into() }));
                    let extra = p.lines.len().saturating_sub(5000);
                    p.lines.drain(..extra);
                    if stick {
                        p.scroll.scroll_to_item(p.lines.len().saturating_sub(1), ScrollStrategy::Bottom);
                    }
                }
                p.data.insert("logs", json!({"groups": r["groups"]}));
                cx.notify();
            });
        })
        .detach();
    }

    fn picked_text(&self) -> String {
        let of = |f: &dyn Fn(&&Line) -> bool| self.lines.iter().filter(|l| f(l)).map(Line::whole).collect::<Vec<_>>().join("\n");
        match self.picked { Some((a, b)) => of(&|l| (a.min(b)..=a.max(b)).contains(&l.n)), None => of(&|_| true) }
    }

    fn log_rows(&mut self, at: Range<usize>, _: &mut Window, cx: &mut Cx) -> Vec<Stateful<Div>> {
        let t = cx.theme();
        let (dim, red, amber, on, over) = (t.muted_foreground, t.danger, t.warning, t.accent, t.muted);
        let sel = self.picked.map(|(a, b)| a.min(b)..=a.max(b));
        self.lines.iter().skip(at.start).take(at.len()).map(|l| {
            let (n, low) = (l.n, l.text.to_lowercase());
            let color = if ["error", "fail", "crash"].iter().any(|w| low.contains(w)) { Some(red) } else if low.contains("warn") { Some(amber) } else { None };
            h_flex().id(("log", n)).h(px(LOG_ROW)).px_2().gap_2().text_size(px(11.)).whitespace_nowrap().cursor_pointer().hover(|d| d.bg(over))
                .when(sel.as_ref().is_some_and(|s| s.contains(&n)), |d| d.bg(on))
                .child(div().w(px(92.)).flex_none().truncate().text_color(dim).child(l.source.clone()))
                .child(div().flex_1().min_w_0().truncate().when_some(color, |d, c| d.text_color(c)).child(l.text.clone()))
                .on_click(cx.listener(move |p, e: &ClickEvent, _, cx| {
                    p.picked = match p.picked { Some((a, _)) if e.modifiers().shift => Some((a, n)), Some((a, b)) if a == n && b == n => None, _ => Some((n, n)) };
                    cx.notify();
                }))
        }).collect()
    }

    fn logs(&self, cx: &mut Cx) -> AnyElement {
        let has: Vec<&str> = all(&self.get("logs")["groups"]).iter().filter_map(|g| g.as_str()).collect();
        let group = self.log_group();
        let items = std::iter::once((String::new(), "All logs".to_string())).chain(GROUPS.iter().filter(|g| has.contains(g) || group == **g).map(|g| (g.to_string(), g.to_string()))).collect();
        let what = if self.picked.is_some() { "Copy picked" } else { "Copy" };
        let to = cx.entity().downgrade();
        v_flex().gap_2()
            .child(h_flex().gap_1p5().child(div().flex_1().child(self.input("log-q"))).child(pick("log-group", items, &group, "All logs", false, move |g, _, cx| {
                let g = g.to_string();
                let _ = to.update(cx, |p, cx| { p.chosen.insert("log-group", g); p.log_again(cx) });
            })))
            .child(h_flex().gap_1p5()
                .child(act("log-pause", if self.paused { "Follow" } else { "Pause" }, "Follow new lines or stop").selected(self.paused).on_click(cx.listener(|p, _, _, cx| { p.paused = !p.paused; cx.notify() })))
                .child(act("log-copy", what, "The lines shown; click picks one, Shift+click a range").on_click(cx.listener(|p, _, window, cx| copy(p.picked_text(), window, cx))))
                .child(act("log-save", "Save", "The lines shown, as a text file").on_click(cx.listener(|p, _, window, cx| { p.picked = None; let t = p.picked_text(); p.save_text("logs", t, window, cx) })))
                .child(act("log-clear", "Clear", "The lines shown here (the log files stay)").on_click(cx.listener(|p, _, _, cx| { p.lines.clear(); p.picked = None; cx.notify() }))))
            .child(div().h(px(320.)).w_full().rounded_md().border_1().border_color(cx.theme().border).bg(cx.theme().muted).py_1()
                .when(self.lines.is_empty(), |d| d.child(muted(if self.typed("log-q", cx).is_empty() && group.is_empty() { "Nothing yet" } else { "Nothing matches" }, cx).px_2()))
                .child(uniform_list("log-lines", self.lines.len(), cx.processor(Self::log_rows)).track_scroll(&self.scroll).size_full()))
            .into_any_element()
    }

    fn save_text(&self, what: &str, t: String, window: &mut Window, cx: &mut Cx) {
        let name = host::file_name(what, &self.phone(cx).map(|p| p.name).unwrap_or_default(), "txt");
        let done = host::save(name, (t + "\n").into_bytes(), cx);
        crate::tell(done, window, cx);
    }

    // ---- Network: an app's requests (host/simnet)

    fn net_again(&mut self, cx: &mut Cx) {
        self.since = 0.0;
        self.requests.clear();
        cx.notify();
    }

    fn read_net(&mut self, window: &mut Window, cx: &mut Cx) {
        if !self.busy.insert("net/log") {
            return;
        }
        let asked = (self.typed("net-q", cx), self.chosen.get("net-app").cloned().unwrap_or_default());
        let t = net::request(self.path(&format!("net/log?after={}&filter={}&app={}", self.since, net::enc(&asked.0), net::enc(&asked.1))), None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update(cx, |p, cx| {
                p.busy.remove("net/log");
                let Ok(r) = r else { return };
                if asked != (p.typed("net-q", cx), p.chosen.get("net-app").cloned().unwrap_or_default()) {
                    return;
                }
                for e in all(&r["entries"]) {
                    match p.requests.iter_mut().find(|x| x["id"] == e["id"]) { Some(x) => *x = e.clone(), None => p.requests.push(e.clone()) }
                }
                p.requests.sort_by(|a, b| num(&a["ts"]).total_cmp(&num(&b["ts"])));
                let extra = p.requests.len().saturating_sub(500);
                p.requests.drain(..extra);
                // from the oldest that isn't finished, else from the last one's end
                let waiting = p.requests.iter().filter(|e| e["pending"] == true).map(|e| num(&e["ts"])).reduce(f64::min);
                let ended = p.requests.iter().filter(|e| e["pending"] != true).map(|e| e["end_ts"].as_f64().unwrap_or(num(&e["ts"]))).fold(p.since, f64::max);
                p.since = waiting.map_or(ended, |w| w - 1e-3);
                p.data.insert("net/log", json!({"captures": r["captures"], "apps": r["apps"], "mocks": r["mocks"]}));
                cx.notify();
            });
        })
        .detach();
    }

    fn app_name(&self, bundle: &str) -> String {
        all(&self.get("net/apps")["apps"]).iter().find(|a| a["bundle_id"] == bundle).and_then(|a| a["name"].as_str()).unwrap_or(bundle).to_string()
    }

    fn capture(&mut self, bundle: String, on: bool, window: &mut Window, cx: &mut Cx) {
        if bundle.is_empty() {
            return toast("Choose an app", window, cx);
        }
        let name = self.app_name(&bundle);
        self.send("net/capture", "net/capture", json!({"app": bundle, "on": on, "relaunch": on}), window, cx, move |_, r, window, cx| {
            toast(if !on { format!("Capture off for {name}") } else if r["hooked"] == false { "Capture on · Hook not started".into() } else { format!("Capturing {name}") }, window, cx)
        });
    }

    fn network(&self, cx: &mut Cx) -> AnyElement {
        let m = self.get("net/log");
        let mine: Vec<(String, String)> = all(&self.get("net/apps")["apps"]).iter().filter(|a| a["user"] == true).map(|a| (text(&a["bundle_id"]), text(&a["name"]))).collect();
        let seen: Vec<(String, String)> = std::iter::once((String::new(), "All apps".to_string())).chain(all(&m["apps"]).iter().map(|a| (text(a), self.app_name(&text(a))))).collect();
        let (to, to2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let choose = |k: &'static str, to: WeakEntity<Panels>| move |v: &str, _: &mut Window, cx: &mut App| {
            let v = v.to_string();
            let _ = to.update(cx, |p, cx| { p.chosen.insert(k, v); if k == "net-app" { p.net_again(cx) } cx.notify() });
        };
        let now = |k: &str| self.chosen.get(k).cloned().unwrap_or_default();
        let sel = self.request.as_ref().map(|r| r["id"].clone());
        let (dim, red, amber, on) = (cx.theme().muted_foreground, cx.theme().danger, cx.theme().warning, cx.theme().accent);
        let rows: Vec<AnyElement> = self.requests.iter().rev().take(200).map(|e| {
            let id = text(&e["id"]);
            let (pending, status, conn) = (e["pending"] == true, e["status"].as_u64(), e["kind"] == "conn");
            let word = if pending { "…".into() } else { status.map_or(if conn { "conn".into() } else { "ERR".to_string() }, |s| s.to_string()) };
            let color = if !pending && (status.is_some_and(|s| s >= 400) || (status.is_none() && !conn)) { Some(red) } else if status.is_some_and(|s| s >= 300) { Some(amber) } else { None };
            let url = format!("{}{}", e["mock"].as_str().map(|m| format!("[{m}] ")).unwrap_or_default(), text(&e["url"]));
            tip(h_flex().id(SharedString::from(format!("req-{id}"))), text(&e["line"])).px_2().py_1().gap_2().text_size(px(11.)).cursor_pointer().hover(|d| d.bg(on)).when(sel.as_ref() == Some(&e["id"]), |d| d.bg(on))
                .child(div().w(px(34.)).flex_none().when_some(color, |d, c| d.text_color(c)).child(word))
                .child(div().w(px(40.)).flex_none().child(text(&e["method"])))
                .child(div().flex_1().min_w_0().truncate().child(url))
                .child(div().flex_none().text_color(dim).child(e["duration_ms"].as_f64().map(|d| format!("{} ms", d.round())).unwrap_or_default()))
                .on_click(cx.listener(move |p, _, window, cx| p.show_request(&id, window, cx)))
                .into_any_element()
        }).collect();
        v_flex().gap_2()
            .children(all(&m["captures"]).iter().map(|c| {
                let a = text(&c["app"]);
                h_flex().gap_2().text_sm().child(div().flex_1().truncate().child(self.app_name(&a))).child(act(format!("stop-{a}"), "Stop", "Capture off for this app").on_click(cx.listener(move |p, _, window, cx| p.capture(a.clone(), false, window, cx))))
            }))
            .child(h_flex().gap_1p5().child(div().flex_1().child(pick("net-cap", mine.clone(), &now("net-cap"), if mine.is_empty() { "No apps of yours" } else { "App" }, mine.is_empty(), choose("net-cap", to))))
                .child(act("net-start", "Capture + relaunch", "Its requests from a fresh launch, HTTPS in the clear (URLSession; other stacks as connections)").on_click(cx.listener(|p, _, window, cx| { let a = p.chosen.get("net-cap").cloned().unwrap_or_default(); p.capture(a, true, window, cx) }))))
            .child(h_flex().gap_1p5().child(div().flex_1().child(self.input("net-q"))).child(pick("net-app", seen, &now("net-app"), "All apps", false, choose("net-app", to2))))
            .child(h_flex().gap_1p5()
                .child(act("net-copy", "Copy", "The requests shown").on_click(cx.listener(|p, _, window, cx| copy(p.request_lines(), window, cx))))
                .child(act("net-save", "Save", "The requests shown, as a text file").on_click(cx.listener(|p, _, window, cx| { let t = p.request_lines(); p.save_text("requests", t, window, cx) })))
                .child(act("net-clear", "Clear", "Empty the recorded requests").on_click(cx.listener(|p, _, window, cx| {
                    let a = p.chosen.get("net-app").cloned().unwrap_or_default();
                    p.send("net/clear", "net/clear", if a.is_empty() { json!({}) } else { json!({"app": a}) }, window, cx, |p, _, _, cx| { p.request = None; p.net_again(cx) })
                }))))
            .child(v_flex().id("requests").max_h(px(288.)).overflow_y_scroll().rounded_md().border_1().border_color(cx.theme().border)
                .when(rows.is_empty(), |d| d.child(muted(if self.typed("net-q", cx).is_empty() && now("net-app").is_empty() { "No requests yet" } else { "Nothing matches" }, cx).p_2()))
                .children(rows))
            .children(self.request.clone().map(|r| self.request_body(&r, cx)))
            .when(!all(&m["mocks"]).is_empty(), |d| d.child(muted(format!("Mocks: {}", all(&m["mocks"]).iter().map(text).collect::<Vec<_>>().join(" · ")), cx)))
            .into_any_element()
    }

    fn request_lines(&self) -> String {
        self.requests.iter().map(|e| text(&e["line"])).collect::<Vec<_>>().join("\n")
    }

    fn show_request(&mut self, id: &str, window: &mut Window, cx: &mut Cx) {
        let t = net::request(self.path(&format!("net/request?id={}", net::enc(id))), None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update_in(cx, |p, window, cx| {
                match r { Ok(v) => p.request = Some(v), Err(e) => failed(e, window, cx) }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_body(&self, r: &Value, cx: &mut Cx) -> Div {
        let head = if r["url"].is_string() { format!("{} {}", text(&r["method"]), text(&r["url"])) } else { format!("{} {}:{}", text(&r["proto"]), text(&r["host"]), text(&r["port"])) };
        let pairs = |o: &Value| o.as_object().map(|o| o.iter().map(|(k, v)| format!("{k}: {}", text(v))).collect::<Vec<_>>().join("\n")).filter(|s| !s.is_empty()).unwrap_or("–".into());
        let body = |k: &str| {
            let (b, size, cut) = (&r[format!("{k}_body")], num(&r[format!("{k}_body_size")]), r[format!("{k}_body_truncated")] == true);
            match b.as_str() {
                None if size > 0.0 => format!("{size} bytes (not kept)"),
                None => "–".into(),
                Some(s) => format!("({size} bytes{}{})\n{}", if r[format!("{k}_body_b64")] == true { ", base64" } else { "" }, if cut { ", cut" } else { "" }, s.chars().take(4000).collect::<String>()),
            }
        };
        let timing = ["dns", "connect", "tls", "send", "wait", "receive", "first_byte", "total"].iter().filter_map(|k| r["timing"][k].as_f64().map(|v| format!("{k} {v}"))).collect::<Vec<_>>().join("  ");
        let conn = r["kind"] == "conn";
        let mut parts = vec![("Timing (ms)", if timing.is_empty() { format!("duration {}", text(&r["duration_ms"])) } else { timing })];
        if conn {
            parts.push(("Bytes", format!("out {}  in {}", r["bytes_out"], r["bytes_in"])));
        } else {
            parts.extend([("Request headers", pairs(&r["req_headers"])), ("Request body", body("req")), ("Response headers", pairs(&r["resp_headers"])), ("Response body", body("resp"))]);
        }
        let e = &r["error"];
        let about = [r["status"].as_u64().map(|s| format!("status {s}")), e.is_object().then(|| format!("{} {}: {}", text(&e["domain"]), text(&e["code"]), text(&e["text"]))), r["protocol"].as_str().map(String::from)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let (url, curl) = (text(&r["url"]), curl(r));
        v_flex().gap_1p5().text_xs()
            .child(div().font_weight(FontWeight::MEDIUM).child(head))
            .when(!conn, |d| d.child(h_flex().gap_1p5().child(act("req-url", "Copy URL", "").on_click(move |_, window, cx| copy(url.clone(), window, cx))).child(act("req-curl", "Copy as curl", "").on_click(move |_, window, cx| copy(curl.clone(), window, cx)))))
            .child(muted(about, cx))
            .children(parts.into_iter().map(|(t, s)| v_flex().gap_1().child(div().font_weight(FontWeight::MEDIUM).child(t)).child(div().id(t).max_h(px(160.)).overflow_y_scroll().p_2().rounded_md().bg(cx.theme().muted).text_size(px(11.)).child(s))))
    }

    // ---- the Accessibility Inspector

    fn read_ax(&mut self, window: &mut Window, cx: &mut Cx) {
        if !self.busy.insert("ax/tree") {
            return;
        }
        let t = net::request(self.path("ax/tree"), None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update(cx, |p, cx| {
                p.busy.remove("ax/tree");
                match r {
                    Ok(t) => {
                        let els = all(&t["elements"]);
                        if let Some(s) = &p.ax_sel {
                            p.ax_sel = els.iter().find(|e| e["ref"] == s["ref"]).cloned();
                        }
                        let hidden = all(&t["hidden"]).len();
                        p.ax_said = format!("{} elements · {} · {} ms{}", els.len(), all(&t["front"]).iter().map(text).collect::<Vec<_>>().join(", "), t["ms"], if hidden > 0 { format!(" · {hidden} hidden from VoiceOver") } else { String::new() });
                        p.data.insert("ax/tree", t);
                    }
                    Err(e) => p.ax_said = e,
                }
                p.ax_draw(cx);
            });
        })
        .detach();
    }

    fn ax_live(&mut self, on: bool, window: &mut Window, cx: &mut Cx) {
        self.screen.update(cx, |s, _| s.ax_live = on);
        if on {
            self.read_ax(window, cx);
        } else {
            (self.ax_sel, self.ax_hover, self.ax_said) = (None, None, String::new());
        }
        self.ax_draw(cx);
    }

    /// The element at a place on the screen: the system's layers first, then the smallest
    fn ax_point(&mut self, x: f32, y: f32, click: bool, cx: &mut Cx) {
        let t = self.get("ax/tree");
        let (px, py) = (x as f64 * num(&t["screen"][0]), y as f64 * num(&t["screen"][1]));
        let rank = |e: &Value| match e["layer"].as_str() { Some("system") => 0, Some("status") => 1, Some("window") => 2, Some("app") => 3, _ => 4 };
        let best = all(&t["elements"]).iter().filter(|e| {
            let f = |i: usize| num(&e["frame"][i]);
            e["offscreen"] != true && e["covered"] != true && px >= f(0) && py >= f(1) && px <= f(0) + f(2) && py <= f(1) + f(3)
        }).min_by_key(|e| (rank(e), e["role"] == "webview", (num(&e["frame"][2]) * num(&e["frame"][3])) as u64)).cloned();
        if click {
            (self.ax_sel, self.ax_mark) = (best, None);
        } else if self.ax_hover != best {
            self.ax_hover = best;
        } else {
            return;
        }
        self.ax_draw(cx);
    }

    /// The frames drawn over the screen
    fn ax_draw(&mut self, cx: &mut Cx) {
        let t = self.get("ax/tree");
        let (sw, sh) = (num(&t["screen"][0]).max(1.0), num(&t["screen"][1]).max(1.0));
        let (blue, green, amber, red, dim) = (cx.theme().primary, cx.theme().success, cx.theme().warning, cx.theme().danger, cx.theme().info);
        let b = |f: &Value, color: Hsla, label: String| AxBox { at: [num(&f[0]) / sw, num(&f[1]) / sh, num(&f[2]) / sw, num(&f[3]) / sh].map(|v| v as f32), color, label };
        let mut boxes = vec![];
        if t["platform"] != "xros" {
            if self.ax_all {
                boxes.extend(all(&t["elements"]).iter().filter(|e| e["offscreen"] != true && e["role"] != "webview").map(|e| b(&e["frame"], dim, String::new())));
            }
            if let Some(m) = &self.ax_mark {
                boxes.push(b(&m["frame"], if m["severity"] == "error" { red } else { amber }, text(&m["rule"])));
            }
            if let Some(h) = self.ax_hover.as_ref().filter(|h| Some(*h) != self.ax_sel.as_ref()) {
                boxes.push(b(&h["frame"], green, [text(&h["role"]), text(&h["label"]).chars().take(40).collect()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")));
            }
            if let Some(s) = &self.ax_sel {
                boxes.push(b(&s["frame"], blue, format!("@{}", text(&s["ref"]))));
            }
        }
        self.screen.update(cx, |s, cx| { s.ax_boxes = boxes; cx.notify() });
        cx.notify();
    }

    fn ax_do(&mut self, action: String, arg: Option<String>, window: &mut Window, cx: &mut Cx) {
        let target = self.ax_sel.as_ref().map(|s| format!("@{}", text(&s["ref"]))).unwrap_or_default();
        self.ax_said = format!("{action}…");
        self.send("ax/action", "ax/action", json!({"target": target, "action": action, "arg": arg}), window, cx, |p, r, window, cx| {
            p.ax_said = text(&r["did"]);
            p.read_ax(window, cx);
        });
    }

    fn audit(&mut self, window: &mut Window, cx: &mut Cx) {
        self.busy.insert("ax/audit");
        let t = net::request(self.path(if self.ax_type { "ax/audit?dynamic_type=1" } else { "ax/audit" }), None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update_in(cx, |p, window, cx| {
                p.busy.remove("ax/audit");
                match r {
                    Ok(a) => {
                        p.data.insert("ax/audit", a);
                        if p.get("ax/tree").is_null() {
                            p.read_ax(window, cx);
                        }
                    }
                    Err(e) => failed(e, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn ax(&self, control: bool, cx: &mut Cx) -> AnyElement {
        let (on, auditing, a) = (self.screen.read(cx).ax_live, self.busy.contains("ax/audit"), self.get("ax/audit").clone());
        let (line, over) = (cx.theme().border, cx.theme().accent);
        let sel = self.ax_sel.clone();
        let mut d = v_flex().gap_2()
            .child(h_flex().flex_wrap().gap_2()
                .child(act("ax-on", "Inspect", "Point at an element, or pick it from the list; touches pause meanwhile").selected(on).on_click(cx.listener(move |p, _, window, cx| p.ax_live(!on, window, cx))))
                .child(act("ax-audit", if auditing { "Auditing…" } else { "Run audit" }, "Accessibility audit of the app in front").disabled(auditing).on_click(cx.listener(|p, _, window, cx| p.audit(window, cx))))
                .child(Checkbox::new("ax-all").label("All frames").checked(self.ax_all).on_click(cx.listener(move |p, b: &bool, window, cx| { p.ax_all = *b; if *b && !on { p.ax_live(true, window, cx) } else { p.ax_draw(cx) } })))
                .when(control, |d| d.child(Checkbox::new("ax-type").label("Dynamic Type").tooltip("The audit also checks the largest text size; the device's changes for a few seconds").checked(self.ax_type).on_click(cx.listener(|p, b: &bool, _, cx| { p.ax_type = *b; cx.notify() })))))
            .when(!self.ax_said.is_empty(), |d| d.child(muted(self.ax_said.clone(), cx)));
        if let Some(s) = &sel {
            let label = text(&s["label"]);
            d = d.child(h_flex().gap_2().text_sm().child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(if label.is_empty() { "(no label)".into() } else { label })).child(badge("", text(&s["role"]))))
                .children(all(&s["properties"]).iter().map(|p| kv(&text(&p[0]), text(&p[1]), "", cx).text_xs()));
            if control {
                let mut acts: Vec<Button> = vec![];
                for x in all(&s["actions"]).iter().filter_map(|x| x.as_str()) {
                    let mut one = |label: String, about: &str, action: String, arg: Option<String>| acts.push(act(format!("ax-do-{label}"), label, about.to_string()).on_click(cx.listener(move |p, _, window, cx| p.ax_do(action.clone(), arg.clone(), window, cx))));
                    if let Some(c) = x.strip_prefix("custom:") {
                        one(c.into(), "Custom action", "custom".into(), Some(c.into()));
                    } else if x == "scroll" {
                        for way in ["up", "down", "left", "right"] {
                            one(format!("Scroll {way}"), "VoiceOver three-finger swipe", "scroll".into(), Some(way.into()));
                        }
                    } else if !x.contains(' ') {
                        one(x.replace('_', " "), "", x.into(), None);
                    }
                }
                d = d.child(h_flex().flex_wrap().gap_1p5().children(acts));
            }
        }
        if on {
            let els: Vec<Value> = all(&self.get("ax/tree")["elements"]).iter().filter(|e| e["role"] != "webview" && e["offscreen"] != true).take(300).cloned().collect();
            d = d.child(v_flex().id("ax-list").max_h(px(224.)).overflow_y_scroll().rounded_md().border_1().border_color(line).text_xs().children(els.into_iter().map(|e| {
                let picked = sel.as_ref().is_some_and(|s| s["ref"] == e["ref"]);
                div().id(SharedString::from(format!("ax-{}", text(&e["ref"])))).px_2().py_1().truncate().cursor_pointer().hover(|d| d.bg(over)).when(picked, |d| d.bg(over)).child(format!("@{} {} {}", text(&e["ref"]), text(&e["role"]), text(&e["label"])))
                    .on_click(cx.listener(move |p, _, _, cx| { (p.ax_sel, p.ax_mark) = (Some(e.clone()), None); p.ax_draw(cx) }))
            })));
        }
        if a.is_object() {
            let json = serde_json::to_string_pretty(&a).unwrap_or_default();
            d = d.child(h_flex().flex_wrap().gap_2().text_xs()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} errors · {} warnings · {} info", a["errors"], a["warnings"], a["infos"])))
                    .child(muted(format!("({} elements of {})", a["checked"], all(&a["apps"]).iter().map(text).collect::<Vec<_>>().join(", ")), cx))
                    .child(act("audit-copy", "Copy JSON", "").on_click(move |_, window, cx| copy(json.clone(), window, cx)))
                    .child(act("audit-close", "Close", "").on_click(cx.listener(|p, _, _, cx| { p.data.remove("ax/audit"); p.ax_mark = None; p.ax_draw(cx) }))))
                .when(all(&a["findings"]).is_empty(), |d| d.child(muted("No issues", cx)))
                .children(all(&a["findings"]).iter().cloned().enumerate().map(|(i, f)| {
                    let marked = self.ax_mark.as_ref() == Some(&f);
                    v_flex().id(("finding", i)).gap_1().p_2().rounded_md().border_1().border_color(line).text_xs().cursor_pointer().hover(|d| d.bg(over)).when(marked, |d| d.bg(over))
                        .child(h_flex().gap_1p5().child(badge(f["severity"].as_str().unwrap_or(""), text(&f["severity"]))).child(text(&f["rule"])).children(f["ref"].as_str().map(|r| format!("@{r}"))))
                        .child(text(&f["message"]))
                        .child(muted(format!("Fix: {}", text(&f["fix"])), cx))
                        .on_click(cx.listener(move |p, _, _, cx| {
                            if let Some(e) = all(&p.get("ax/tree")["elements"]).iter().find(|e| !f["ref"].is_null() && e["ref"] == f["ref"]).cloned() {
                                p.ax_sel = Some(e);
                            }
                            p.ax_mark = Some(f.clone());
                            p.ax_draw(cx)
                        }))
                }))
                .children(all(&a["notes"]).iter().map(|n| muted(text(n), cx)));
        }
        d.into_any_element()
    }

    // ---- Web Inspector: the device's inspectable pages

    fn web(&self, cx: &mut Cx) -> AnyElement {
        let (busy, r) = (self.busy.contains("web"), self.get("web"));
        let pages: Vec<(Value, String)> = all(&r["apps"]).iter().flat_map(|a| { let n = a["name"].as_str().or(a["bundle"].as_str()).unwrap_or("").to_string(); all(&a["pages"]).iter().map(move |p| (p.clone(), n.clone())) }).collect();
        v_flex().gap_2()
            .child(h_flex().child(act("web-find", if busy { "Looking…" } else { "Find web pages" }, "Safari pages and inspectable web views, in Web Inspector").disabled(busy).on_click(cx.listener(|p, _, window, cx| {
                p.busy.insert("web");
                let t = net::request(format!("/api/web/{}", net::enc(&p.id)), None, cx);
                cx.spawn_in(window, async move |this, cx| {
                    let r = t.await;
                    let _ = this.update(cx, |p, cx| { p.busy.remove("web"); p.data.insert("web", r.unwrap_or_else(|e| json!({"ui_error": e}))); cx.notify() });
                }).detach();
                cx.notify();
            }))))
            .children(r["ui_error"].as_str().map(|e| div().text_xs().text_color(cx.theme().danger).child(e.to_string())))
            .when(r.is_object() && r["ui_error"].is_null() && pages.is_empty(), |d| d.child(muted("No inspectable pages", cx)))
            .children(pages.into_iter().map(|(p, app)| {
                let href = text(&p["href"]);
                let title = p["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("(untitled)").to_string();
                h_flex().gap_2().text_xs().child(act(format!("web-{href}"), "Inspect", text(&p["url"])).on_click(move |_, _, cx| cx.open_url(&if href.starts_with('/') { net::with_token(&href) } else { href.clone() }))).child(div().truncate().child(format!("{title} · {app}")))
            }))
            .into_any_element()
    }

    // ---- Performance

    fn perf(&self, control: bool, cx: &mut Cx) -> AnyElement {
        let d = self.get("detail");
        if d.is_null() || d["phase"] == "Off" {
            return muted("Off", cx).into_any_element();
        }
        let procs = all(&d["procs"]);
        let max = procs.iter().map(|p| num(&p["memory_mb"])).fold(1.0, f64::max);
        let (dim, track, fill) = (cx.theme().muted_foreground, cx.theme().muted, cx.theme().foreground.opacity(0.7));
        let line = |id: String, name: String, about: String, m: f64, c: f64, bar: bool| {
            tip(h_flex().id(SharedString::from(id)), about).gap_2().py_0p5().text_xs().child(div().flex_1().min_w_0().truncate().child(name))
                .child(div().w(px(56.)).h_1().rounded_full().when(bar, |d| d.bg(track).child(div().h_1().rounded_full().bg(fill).w(relative((m / max).max(0.03) as f32)))))
                .child(div().w(px(56.)).text_right().child(format!("{} MB", m.round()))).child(div().w(px(36.)).text_right().when(c > 50.0, |d| d.text_color(cx.theme().warning)).child(format!("{}%", c.round())))
        };
        let g = &d["gpu"];
        let more = (num(&d["processes"]) as usize).saturating_sub(procs.len());
        v_flex().gap_2()
            .when(control, |x| x.child(h_flex().child(act("profile", if self.busy.contains("profile") { "Profiling…" } else { "Profile 5 s" }, "5 s CPU profile of the app in front (speedscope JSON)").on_click(cx.listener(|p, _, window, cx| {
                let name = host::file_name("profile", &p.phone(cx).map(|p| p.name).unwrap_or_default(), "json");
                let t = host::save_url(p.path("profile.json?secs=5"), name, cx);
                crate::tell(t, window, cx);
            })))))
            .child(kv("Screen updates", if self.fps.2 >= 1.0 { format!("{} fps", self.fps.2.round()) } else { "Idle".into() }, "", cx))
            .child(v_flex().children(procs.iter().map(|p| line(format!("p{}", p["pid"]), text(&p["name"]), format!("{} · pid {}", text(&p["name"]), p["pid"]), num(&p["memory_mb"]), num(&p["cpu_pct"]), true)))
                .when(g.is_object(), |x| x.child(line("p-gpu".into(), if num(&g["users"]) > 1.0 { format!("GPU helper (mtlvk) · shared by {}", g["users"]) } else { "GPU helper (mtlvk)".into() }, format!("Metal on Vulkan, outside this device's memory · pid {}", g["pid"]), num(&g["memory_mb"]), num(&g["cpu_pct"]), false).border_t_1().border_color(cx.theme().border))))
            .when(more > 0, |x| x.child(div().text_xs().text_color(dim).child(format!("and {more} smaller ones"))))
            .into_any_element()
    }

    // ---- Features: the set, each switch, what it saves

    fn features(&self, cx: &mut Cx) -> AnyElement {
        let f = self.get("features");
        let v = all(&f["features"]).to_vec();
        let off: Vec<String> = v.iter().filter(|x| x["enabled"] != true).map(|x| text(&x["title"])).collect();
        let name = match f["preset"].as_str() { Some("full") => "Full set", Some("lean") => "Lean set", Some("minimal") => "Minimal set", _ if off.is_empty() => "Everything on", _ => "Custom" };
        let summary = if f.is_null() { String::new() } else if off.is_empty() { name.into() } else { format!("{name} · {} off", off.len()) };
        let saving: f64 = v.iter().filter(|x| x["enabled"] != true && x["default"] == true).map(|x| num(&x["cost_mb"])).sum();
        self.fold("features", "Features", summary, cx, |p, cx| {
            let f = p.get("features");
            if f.is_null() {
                return muted("Reading…", cx).into_any_element();
            }
            let to = cx.entity();
            v_flex().gap_2().child(seg("preset", &[("full", "Full"), ("lean", "Lean"), ("minimal", "Minimal")], f["preset"].as_str().unwrap_or(""), false, move |s, window, cx| to.update(cx, |p, cx| p.post("features", json!({"preset": s}), "", window, cx))))
                .children(v.iter().map(|x| {
                    let (id, cost) = (text(&x["id"]), num(&x["cost_mb"]));
                    let sw = Switch::new(SharedString::from(format!("feat-{id}"))).small().checked(x["enabled"] == true).on_click(cx.listener(move |p, on: &bool, window, cx| p.post("features", json!({"id": id, "on": on}), "", window, cx)));
                    row(&text(&x["title"]), &[text(&x["desc"]), text(&x["tech"])].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"), h_flex().gap_2().when(cost > 0.0, |d| d.child(muted(format!("{cost} MB"), cx))).child(sw))
                }))
                .when(saving > 0.0, |d| d.child(muted(format!("Saving {saving} MB"), cx)))
                .children(p.restart_line(f, cx))
                .into_any_element()
        })
    }

    // ---- GPU

    fn gpu(&self, cx: &mut Cx) -> AnyElement {
        self.fold("gpu", "GPU", text(&self.get("gpu")["label"]), cx, |p, cx| {
            let g = p.get("gpu");
            if g.is_null() {
                return muted("Reading…", cx).into_any_element();
            }
            let to = cx.entity();
            let items = all(&g["choices"]).iter().map(|c| (text(&c["value"]), text(&c["label"]))).collect();
            v_flex().gap_2()
                .child(field("GPU", "The GPU Metal runs on (MTLVK_DEVICE_ID); devices on the same GPU share one helper · Auto: a discrete GPU first · CPU: slow · Applies at next start", pick("gpu-pick", items, g["gpu"].as_str().unwrap_or(""), g["label"].as_str().unwrap_or(""), g["metal"] != true, move |v, window, cx| to.update(cx, |p, cx| p.post("gpu", json!({"gpu": v}), "Saved · applies at next start", window, cx)))))
                .children(g["renders_on"].as_str().map(|r| kv("Now", r.to_string(), "", cx)))
                .children(p.restart_line(g, cx))
                .into_any_element()
        })
    }

    // ---- Simulate

    fn simulate(&self, cx: &mut Cx) -> AnyElement {
        let s = self.get("simulate");
        if s.is_null() {
            return muted("Reading…", cx).into_any_element();
        }
        let (running, off, busy) = (s["phase"] == "Running", s["phase"] == "Off", self.busy.contains("simulate"));
        let idle = !busy && (running || off);
        let size = text(&s["content_size"]);
        let set = |k: &'static str, said: &'static str| { let to = cx.entity(); move |v: &str, window: &mut Window, cx: &mut App| { let b = json!({k: v}); to.update(cx, |p, cx| p.post("simulate", b, format!("{said} {v}"), window, cx)) } };
        let (a, b, c) = (set("appearance", "Appearance:"), set("content_size", "Text size:"), set("fidelity", "Fidelity:"));
        let now = |k: &str| text(&s[k]);
        v_flex().gap_3()
            .when(!running || busy, |d| d.child(muted(if busy { "Working…" } else if off { "Applies at next start" } else { "Starting or stopping" }, cx)))
            .child(field("Appearance", "Features › Toggle Appearance", seg("sim-look", &[("light", "Light"), ("dark", "Dark")], &now("appearance"), !idle, a)))
            .child(field("Text size", "Dynamic Type", seg("sim-size", &SIZES, &size, !idle, b)))
            .when(size.starts_with("accessibility"), |d| d.child(muted(format!("Now {size}"), cx)))
            .child(row("Increase Contrast", "Settings › Accessibility › Display & Text Size", Switch::new("sim-contrast").small().checked(s["increase_contrast"] == true).disabled(!idle).on_click(cx.listener(|p, on: &bool, window, cx| p.post("simulate", json!({"increase_contrast": on}), if *on { "Increase Contrast on" } else { "Increase Contrast off" }, window, cx)))))
            .child(field("Fidelity", "Fast: 2x scale, Reduce Transparency and Motion on. High: the model's own scale and every effect. Scale changes at next start", seg("sim-fid", &[("fast", "Fast"), ("high", "High")], &now("fidelity"), !idle, c)))
            .child(row("Connect Hardware Keyboard", "Off: the on-screen keyboard shows on every text field", Switch::new("sim-hwkb").small().checked(s["hw_keyboard"] == true).disabled(!idle).on_click(cx.listener(|p, on: &bool, window, cx| p.post("simulate", json!({"hw_keyboard": on}), if *on { "Hardware keyboard connected" } else { "Hardware keyboard disconnected" }, window, cx)))))
            .child(h_flex().child(act("sim-kb", "Toggle Software Keyboard", "Needs a focused text field").disabled(!running).on_click(cx.listener(|p, _, _, cx| p.screen.read(cx).send(json!({"t": "sys", "a": "soft_keyboard"}))))))
            .into_any_element()
    }

    // ---- Location

    fn set_place(&mut self, window: &mut Window, cx: &mut Cx) {
        let p = self.typed("place", cx);
        if !p.is_empty() {
            self.post("location", json!({"point": p}), "Location set", window, cx);
        }
    }

    fn location(&self, cx: &mut Cx) -> AnyElement {
        let l = self.get("location");
        let c = &l["current"];
        let now = match c["kind"].as_str() { Some("point") => format!("{:.4}, {:.4}", num(&c["lat"]), num(&c["lon"])), Some("scenario") => text(&c["name"]), Some("route") => format!("Route · {} places", all(&c["points"]).len()), _ => String::new() };
        self.fold("location", "Location", now.clone(), cx, |p, cx| {
            let l = p.get("location");
            if l.is_null() {
                return muted("Reading…", cx).into_any_element();
            }
            let running = p.screen.read(cx).running() && l["running"] == true;
            let idle = running && !p.busy.contains("location");
            let scen: Vec<(String, String)> = all(&l["scenarios"]).iter().map(|n| (text(n), text(n))).collect();
            let chosen = p.chosen.get("scenario").cloned().unwrap_or_default();
            let places = p.route.read(cx).value().lines().filter(|l| !l.trim().is_empty()).count();
            let to = cx.entity();
            v_flex().gap_3()
                .when(!running, |d| d.child(muted("Not running", cx)))
                .when(!now.is_empty(), |d| d.child(kv("Now", now, "", cx)))
                .child(field("Place", "Latitude, longitude, or a Google Maps, Apple Maps or OpenStreetMap link with the place in it", h_flex().gap_1p5().child(div().flex_1().child(p.input("place").disabled(!idle))).child(act("loc-set", "Set", "").disabled(!idle || p.typed("place", cx).is_empty()).on_click(cx.listener(|p, _, window, cx| p.set_place(window, cx))))))
                .when(!scen.is_empty(), |d| d.child(field("Scenario", "Apple's moving scenarios: a run, a bike ride, a freeway drive", h_flex().gap_1p5()
                    .child(div().flex_1().child(pick("loc-scen", scen, &chosen, "Pick one", !idle, move |v, _, cx| { let v = v.to_string(); to.update(cx, |p, cx| { p.chosen.insert("scenario", v); cx.notify() }) })))
                    .child(act("loc-run", "Run", "").disabled(!idle || chosen.is_empty()).on_click(cx.listener(|p, _, window, cx| { let n = p.chosen.get("scenario").cloned().unwrap_or_default(); p.post("location", json!({"scenario": n}), n, window, cx) }))))))
                .child(field("Route", "Two or more places, one per line: the device moves along them at the speed below", Textarea::new(&p.route).h(px(72.)).disabled(!idle)))
                .child(h_flex().items_end().gap_1p5().child(field("Speed", "Metres per second: 1.4 walking, 5 cycling, 14 a city drive, 30 a highway", div().w(px(88.)).child(p.input("speed").disabled(!idle))))
                    .child(act("loc-go", "Start route", "").disabled(!idle || places < 2).on_click(cx.listener(|p, _, window, cx| {
                        let s = p.typed("speed", cx);
                        // not a number: sent as typed, so the hub says what is wrong
                        let s = if s.is_empty() { Value::Null } else { s.parse::<f64>().map(Value::from).unwrap_or(Value::String(s)) };
                        let r = p.route.read(cx).value().to_string();
                        p.post("location", json!({"route": r, "speed": s}), "Route started", window, cx)
                    })))
                    .child(act("loc-clear", "Clear", "").disabled(!idle).on_click(cx.listener(|p, _, window, cx| p.post("location", json!({"clear": true}), "Location cleared", window, cx)))))
                .into_any_element()
        })
    }

    // ---- Limits

    fn limits(&self, cx: &mut Cx) -> AnyElement {
        let d = self.get("limits");
        let set = LIMITS.iter().filter(|l| !text(&d[l.0]).is_empty()).map(|l| format!("{} {}", l.1, text(&d[l.0]))).collect::<Vec<_>>().join(" · ");
        self.fold("limits", "Limits", set, cx, |p, cx| {
            let d = p.get("limits");
            if d.is_null() {
                return muted("Reading…", cx).into_any_element();
            }
            let owner = d["owner"] == true;
            let changed = |p: &Panels, cx: &App| -> serde_json::Map<String, Value> { LIMITS.iter().filter_map(|(k, ..)| { let v = p.typed(&format!("l:{k}"), cx); (v != text(&p.get("limits")[*k]).trim()).then(|| (k.to_string(), json!(v))) }).collect() };
            let dirty = !changed(p, cx).is_empty();
            v_flex().gap_2().children(["l:mem_max", "l:cpu_quota", "l:cpu_weight", "l:io_max", "l:io_iops"].into_iter().zip(LIMITS).map(|(i, (_, label, about))| row(label, about, div().w(px(150.)).child(p.input(i).disabled(!owner)))))
                .when(owner, |d| d.child(h_flex().justify_end().child(act("lim-save", if p.busy.contains("limits") { "Saving…" } else { "Save" }, "Applies at next start").disabled(!dirty || p.busy.contains("limits")).on_click(cx.listener(move |p, _, window, cx| {
                    let b = Value::Object(changed(p, cx));
                    p.send("limits", "limits", b, window, cx, |p, _, window, cx| { toast("Saved · applies at next start", window, cx); p.load("limits", window, cx) })
                })))))
                .into_any_element()
        })
    }

    // ---- Advanced: the boot settings, the device's paths and ids, install an app

    fn save_setting(&mut self, k: &'static str, window: &mut Window, cx: &mut Cx) {
        let v = self.typed(k, cx);
        if self.get("settings").is_object() && v != text(&self.get("settings")["settings"][k]).trim() {
            self.save_settings(json!({k: v}), window, cx);
        }
    }

    fn save_settings(&mut self, b: Value, window: &mut Window, cx: &mut Cx) {
        self.send("settings", "settings", b, window, cx, |p, v, window, cx| {
            if let Some(d) = p.data.get_mut("settings") {
                d["settings"] = v["settings"].clone();
            }
            toast("Saved · applies at next start", window, cx);
        });
    }

    fn install_path(&mut self, window: &mut Window, cx: &mut Cx) {
        let a = self.typed("app", cx);
        if !a.is_empty() {
            self.send("install", "install", json!({"path": a}), window, cx, |_, r, window, cx| toast(r["message"].as_str().unwrap_or("Installed").to_string(), window, cx));
        }
    }

    fn install_picked(&mut self, window: &mut Window, cx: &mut Cx) {
        let id = self.id.clone();
        let _ = self.hub.update(cx, |h, cx| h.pick_app(id, window, cx));
    }

    fn advanced(&self, phone: &Phone, cx: &mut Cx) -> AnyElement {
        let d = self.get("settings");
        if d.is_null() {
            return muted("Reading…", cx).into_any_element();
        }
        let (s, retail, off) = (&d["settings"], phone.retail, phone.state != "running" || self.busy.contains("install"));
        let set = |k: &'static str| { let to = cx.entity(); move |v: &str, window: &mut Window, cx: &mut App| { let b = json!({k: v}); to.update(cx, |p, cx| p.save_settings(b, window, cx)) } };
        let (gfx, jobs) = (set("metal"), set("jobs"));
        let facts: Vec<Div> = d["facts"].as_object().map(|f| f.iter().map(|(k, v)| kv(k, text(v), &text(v), cx).text_xs()).collect()).unwrap_or_default();
        v_flex().gap_3()
            .child(field("Graphics", "X86SIM_METAL · Applies at next start", seg("adv-gfx", if retail { &[("all", "GPU"), ("0", "Software")] } else { &[("all", "GPU"), ("backboardd", "System only"), ("0", "Software")] }, &text(&s["metal"]), false, gfx)))
            .when(!retail, |x| x.child(field("Background services", "A64_JOBS · Full adds widgets; Slim and Minimal are for tests · Applies at next start", seg("adv-jobs", &[("std", "Standard"), ("full", "Full"), ("slim", "Slim"), ("min", "Minimal")], &text(&s["jobs"]), false, jobs))))
            .child(field("Memory cap", "X86SIM_MEM_MAX (systemd MemoryMax), e.g. 6G · Applies at next start", div().w(px(128.)).child(self.input("mem_max"))))
            .when(!retail, |x| x.child(row("Share the GPU helper", "One mtlvk for all running devices · Applies at next start", Switch::new("adv-share").small().checked(s["share_mtlvk"] == true).on_click(cx.listener(|p, on: &bool, window, cx| p.save_settings(json!({"share_mtlvk": on}), window, cx))))))
            .child(field("Extra environment", "For every program of the device · Applies at next start", self.input("extra_env")))
            .child(field("Install an app", ".app, .ipa or .xcarchive: pick one, or give a path on this machine", h_flex().gap_1p5()
                .child(act("adv-file", "File…", "").icon(icon("upload")).disabled(off).on_click(cx.listener(|p, _, window, cx| p.install_picked(window, cx))))
                .child(div().flex_1().child(self.input("app")))
                .child(act("adv-install", if self.busy.contains("install") { "Installing…" } else { "Install" }, "").disabled(off || self.typed("app", cx).is_empty()).on_click(cx.listener(|p, _, window, cx| p.install_path(window, cx))))))
            .child(v_flex().gap_1().children(facts))
            .into_any_element()
    }

    // ---- Pair

    fn pair_act(&mut self, what: &'static str, body: Value, window: &mut Window, cx: &mut Cx) {
        self.send("pair", what, body, window, cx, move |_, r, window, cx| {
            let again = all(&r["restarting"]).iter().map(text).collect::<Vec<_>>().join(", ");
            toast(if !again.is_empty() { format!("Restarting {again}…") } else { match what { "pair" => "Paired".into(), "unpair" => "Unpaired".into(), _ => "Done".into() } }, window, cx)
        });
    }

    fn pair(&self, phone: &Phone, cx: &mut Cx) -> AnyElement {
        let watch = phone.platform == "watchos";
        let free: Vec<(String, String)> = self.hub.upgrade().map(|h| h.read(cx).phones.iter().filter(|x| x.pairable && if watch { x.platform == "ios" } else { x.platform == "watchos" && x.pairs.is_empty() }).map(|x| (x.id.clone(), x.name.clone())).collect()).unwrap_or_default();
        let items: Vec<(String, String)> = (!watch).then(|| ("new".to_string(), "New watch".to_string())).into_iter().chain(free).collect();
        let sel = self.chosen.get("pair").filter(|s| items.iter().any(|i| i.0 == **s)).cloned().or_else(|| items.first().map(|i| i.0.clone())).unwrap_or_default();
        let summary = phone.pair.as_ref().map(|p| p.peer_name.clone()).unwrap_or_else(|| if phone.pairs.is_empty() { String::new() } else { "Inactive".into() });
        let (pairs, pending) = (phone.pairs.clone(), phone.pair_pending && phone.state == "running");
        self.fold("pair", "Pair", summary, cx, |_, cx| {
            let to = cx.entity();
            v_flex().gap_2()
                .children(pairs.iter().map(|pr| {
                    let (a, b, c, peer, hub) = (pr.id.clone(), pr.id.clone(), pr.id.clone(), pr.peer.clone(), self.hub.clone());
                    h_flex().flex_wrap().gap_2().text_sm()
                        .child(div().id(SharedString::from(format!("peer-{}", pr.id))).flex_1().truncate().cursor_pointer().child(pr.peer_name.clone()).on_click(move |_, window, cx| if let Some(id) = peer.clone() { let _ = hub.update(cx, |h, cx| h.open(id, window, cx)); }))
                        .child(badge(if pr.active { "success" } else { "" }, if pr.active { "Active" } else { "Inactive" }))
                        .when(!pr.active, |d| d.child(act(format!("pa-{a}"), "Make active", "").on_click(cx.listener(move |p, _, window, cx| p.pair_act("pair_activate", json!({"pair": a}), window, cx)))))
                        .child(Switch::new(SharedString::from(format!("pt-{b}"))).small().label("Together").tooltip("Start and stop both devices together").checked(pr.together).on_click(cx.listener(move |p, on: &bool, window, cx| p.pair_act("pair_set", json!({"pair": b, "together": on}), window, cx))))
                        .child(act(format!("pu-{c}"), "Unpair", "").danger().on_click(cx.listener(move |p, _, window, cx| p.pair_act("unpair", json!({"pair": c}), window, cx))))
                }))
                .when(pending, |d| d.child(h_flex().gap_2().child(badge("warning", "Restart pending")).child(act("pair-apply", "Restart to apply", "").on_click(cx.listener(|p, _, window, cx| p.pair_act("pair_apply", json!({}), window, cx))))))
                .when(!(watch && !pairs.is_empty()), |d| d.child(h_flex().gap_2()
                    .child(div().flex_1().child(pick("pair-pick", items.clone(), &sel, if watch { "No iPhone" } else { "Watch" }, items.is_empty(), move |v, _, cx| { let v = v.to_string(); to.update(cx, |p, cx| { p.chosen.insert("pair", v); cx.notify() }) })))
                    .child(act("pair-go", "Pair", if watch { "Pair with this iPhone" } else { "New watch: one made for this iPhone" }).disabled(sel.is_empty()).on_click(cx.listener(move |p, _, window, cx| p.pair_act("pair", if watch { json!({"phone": sel}) } else { json!({"watch": sel}) }, window, cx))))))
                .into_any_element()
        })
    }

    // ---- Share: who reaches this device

    fn reach(&mut self, cx: &mut Cx) {
        let (u, l) = (net::request("/api/urls".into(), None, cx), net::request("/api/links".into(), None, cx));
        cx.spawn(async move |this, cx| {
            let (u, l) = (u.await, l.await);
            let _ = this.update(cx, |p, cx| {
                if let (Ok(u), Ok(l)) = (u, l) {
                    let up: Vec<&str> = all(&u["tunnels"]).iter().filter(|t| t["state"] == "up").map(|t| match t["kind"].as_str().unwrap_or("") { "tailscale" => "Tailscale", "funnel" => "Funnel", "cloudflared" => "Cloudflare", o => o }).collect();
                    let mine = all(&l).iter().filter(|x| x["phone"].is_null() || x["phone"] == p.id.as_str()).count();
                    p.data.insert("share", json!({"up": up.join(", "), "links": mine}));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn share(&self, cx: &mut Cx) -> AnyElement {
        let (s, id) = (self.get("share"), self.id.clone());
        let (up, n) = (text(&s["up"]), num(&s["links"]));
        v_flex().gap_2()
            .child(kv("Reachable", if up.is_empty() { "This machine only".into() } else { up }, "", cx))
            .child(kv("Links", if n > 0.0 { format!("{n} for this device") } else { "None yet".into() }, "", cx))
            .child(h_flex().child(act("share-new", "Make a link…", "").on_click(cx.listener(move |p, _, window, cx| {
                crate::pages::Pages::dialog(crate::pages::Route::Share(Some(id.clone())), "Share", 600., p.hub.clone(), window, cx)
            }))))
            .into_any_element()
    }

    // ---- Sound and stream

    fn stream(&self, control: bool, cx: &mut Cx) -> AnyElement {
        let s = self.screen.read(cx);
        let (st, mic, can, size, codec) = (s.stream.clone(), s.mic_on, s.sound.can_record(), s.size, text(&s.hello["codec"]));
        let set = |k: &'static str| { let s = self.screen.clone(); move |v: &str, _: &mut Window, cx: &mut App| { let v = v.to_string(); s.update(cx, |s, cx| s.set_stream(k, &v, cx)) } };
        let (q, r, c, f) = (set("quality"), set("res"), set("codec"), set("fps"));
        let word = match codec.as_str() { "raw" => "Unencoded", "h264" => "H.264", c => c };
        v_flex().gap_3()
            .child(field("Volume", "Here only", h_flex().gap_3().child(Slider::new(&self.volume).flex_1()).when(control, |d| d.child(act("mic", "Mic", if can { "Your microphone into the device" } else { "Needs HTTPS or localhost" }).icon(icon("mic")).selected(mic).disabled(!can).on_click(cx.listener(|p, _, window, cx| p.screen.update(cx, |s, cx| s.toggle_mic(window, cx))))))))
            // (the desktop app gets the pixels themselves)
            .when(cfg!(target_family = "wasm"), |d| d.child(field("Quality", "Of an encoded stream", seg("st-q", &[("0", "Low"), ("1", "Medium"), ("2", "High")], &st.quality, false, q)))
                .child(field("Resolution", "Of an encoded stream · Sharp: twice the size shown, for finer colour", seg("st-r", &[("0", "Auto"), ("1", "Sharp")], &st.res, false, r))))
            .when(cfg!(target_family = "wasm"), |d| d.child(field("Codec", "Auto: unencoded on the hub's own machine, else H.264", seg("st-c", &[("h264", "Auto"), ("jpeg", "JPEG")], &st.codec, false, c))))
            .child(field("Frame rate", "Auto: what the stream takes", seg("st-f", &[("0", "Auto"), ("15", "15"), ("30", "30"), ("60", "60")], &st.fps, false, f)))
            .when(size.0 > 0, |d| d.child(muted(format!("{word} {}×{} · {} fps", size.0, size.1, self.fps.2.round()), cx)))
            .into_any_element()
    }

    fn keys(&self, platform: &str, mouse: bool, cx: &App) -> AnyElement {
        let wheel = match platform { "watchos" => "Digital Crown", "tvos" => "swipe the remote", _ => "scroll" };
        let mut l = match (platform, mouse) {
            (_, true) => vec![("Mouse", "the Mac's: hover, click, drag"), ("Ctrl", "Command")],
            ("xros", _) => vec![("Mouse", "the system pointer: hover, click, drag")],
            ("tvos", _) => vec![("Arrows, Enter, Esc", "move, select, back"), ("Click", "select")],
            _ => vec![("Click / drag", "touch"), ("Alt + drag", "pinch / rotate"), ("Shift + drag", "two-finger pan")],
        };
        l.extend([("Wheel", wheel), ("Keys", "the device's keyboard"), ("Tab", "leaves the screen, unless Send Tab is on"), ("Ctrl+V", "paste")]);
        l.extend(if platform == "tvos" { [("F1, F2", "TV, Play / Pause"), ("F3, F4", "volume")] } else { [("F1, F2", "Home, Lock"), ("F3, F4", "volume")] });
        v_flex().gap_1().children(l.into_iter().map(|(k, v)| kv(k, v, "", cx).text_xs())).into_any_element()
    }

    fn phone(&self, cx: &App) -> Option<Phone> {
        self.hub.upgrade()?.read(cx).phones.iter().find(|p| p.id == self.id).cloned()
    }
}

/// A request as a curl command
fn curl(r: &Value) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let mut p = vec![format!("curl -X {}", r["method"].as_str().unwrap_or("GET")), q(&text(&r["url"]))];
    p.extend(r["req_headers"].as_object().into_iter().flatten().map(|(k, v)| format!("-H {}", q(&format!("{k}: {}", text(v))))));
    if let Some(b) = r["req_body"].as_str().filter(|_| r["req_body_b64"] != true) {
        p.push(format!("--data-raw {}", q(b)));
    }
    p.join(" ")
}

impl Render for Panels {
    fn render(&mut self, _: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let Some(phone) = self.phone(cx) else { return div().into_any_element() };
        let (control, owner, one) = self.hub.upgrade().map(|h| { let m = &h.read(cx).me; (m.role == "control", m.owner, m.phone.is_some()) }).unwrap_or_default();
        let s = self.screen.read(cx);
        let (platform, two, mouse) = (s.platform(), s.hello["two_screens"] == true, s.hello["mouse"] == true);
        let has = |c: &str| phone.caps.iter().any(|x| x == c);
        let ios = platform == "ios";
        let mut all: Vec<AnyElement> = vec![self.overview(cx).into_any_element()];
        if control && platform == "tvos" {
            all.push(self.fold("remote", "Siri Remote", "", cx, |p, cx| p.remote(cx)));
        }
        if control && ios && two {
            all.push(self.fold("hinge", "Hinge", "", cx, |p, cx| p.hinge_body(cx)));
        }
        let mut f = vec![];
        if control {
            let n = if self.lines.is_empty() || !self.open.contains("logs") { String::new() } else { format!("{} lines", self.lines.len()) };
            f.push(self.fold("logs", "Logs", n, cx, |p, cx| p.logs(cx)));
        }
        if control && ios && has("network") {
            f.push(self.fold("network", "Network", "", cx, |p, cx| p.network(cx)));
        }
        if has("ax") {
            f.push(self.fold("ax", "Accessibility", "", cx, |p, cx| p.ax(control, cx)));
        }
        if control && platform != "watchos" && has("web_inspector") {
            f.push(self.fold("web", "Web Inspector", "", cx, |p, cx| p.web(cx)));
        }
        f.push(self.fold("perf", "Performance", "", cx, |p, cx| p.perf(control, cx)));
        all.extend(self.group("Inspect", f, cx));
        let mut f = vec![];
        if control {
            if ios && has("switches") {
                f.push(self.features(cx));
            }
            f.push(self.gpu(cx));
            if has("simulate") {
                f.push(self.fold("simulate", "Simulate", "", cx, |p, cx| p.simulate(cx)));
            }
            if matches!(platform.as_str(), "ios" | "watchos") && has("settings") {
                f.push(self.location(cx));
            }
            f.push(self.limits(cx));
            if owner {
                f.push(self.fold("adv", "Advanced", "", cx, |p, cx| p.advanced(&phone, cx)));
            }
            if !one && phone.pairable {
                f.push(self.pair(&phone, cx));
            }
        }
        all.extend(self.group("Device", f, cx));
        let mut f = vec![];
        if owner {
            f.push(self.fold("share", "Share", "", cx, |p, cx| p.share(cx)));
        }
        f.push(self.fold("av", "Sound and stream", "", cx, |p, cx| p.stream(control, cx)));
        if control {
            f.push(self.fold("keys", "Keyboard and mouse", "", cx, |p, cx| p.keys(&platform, mouse, cx)));
        }
        all.extend(self.group(if cfg!(target_family = "wasm") { "This browser" } else { "This window" }, f, cx));
        v_flex().id("panels").size_full().overflow_y_scroll().bg(cx.theme().background).children(all).into_any_element()
    }
}
