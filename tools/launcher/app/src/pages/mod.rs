//! The hub's pages beside the devices' own: what each shows is read again as long as it is open. A dialog that needs the
//! hub (a device to add, Xcode, a version to delete, a link) is such a page in a dialog. Server: core share/hub/.
mod account;
mod aot;
mod develop;
mod devices;
mod limits;
mod pools;
mod settings;
mod setup;
mod share;
mod versions;

use crate::assets::icon;
use crate::{Hub, dialogs, net, ui::*};
use gpui_kit::component::{ActiveTheme, Sizable, WindowExt, button::{Button, ButtonVariants}, h_flex, input::{Input, InputEvent, InputState}, progress::Progress, v_flex};
use gpui_kit::{prelude::*, *};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

#[derive(Clone, PartialEq, Debug)]
pub enum Route {
    Devices,
    Develop,
    Versions,
    Pretranslate,
    Settings,
    Setup,
    /// an MCP client's sign-in that waits for the owner
    OAuth(String),
    // in a dialog
    Add,
    Xcode(u64),
    Delete { build: String, title: String },
    /// links: of a device, or of any
    Share(Option<String>),
}

impl Route {
    pub fn title(&self) -> &'static str {
        match self {
            Route::Devices | Route::Add => "Devices",
            Route::Develop | Route::Xcode(_) => "Develop",
            Route::Versions | Route::Delete { .. } => "Versions",
            Route::Pretranslate => "Pre-translate",
            Route::Settings => "Settings",
            Route::Setup => "Setup",
            Route::OAuth(_) => "Connect an agent",
            Route::Share(_) => "Share",
        }
    }
    /// Its place in the address, as links in the wild have them
    pub fn hash(&self) -> String {
        match self {
            Route::Develop => "#/develop".into(),
            Route::Versions => "#/versions".into(),
            Route::Pretranslate => "#/aot".into(),
            Route::Settings => "#/settings".into(),
            Route::Setup => "#/setup".into(),
            Route::OAuth(id) => format!("#/oauth/{id}"),
            _ => "#/".into(),
        }
    }
    pub fn of(hash: &str) -> Route {
        match hash.trim_start_matches("#/").split_once('/').unwrap_or((hash.trim_start_matches("#/"), "")) {
            ("develop", _) => Route::Develop,
            ("versions", _) => Route::Versions,
            ("aot", _) => Route::Pretranslate,
            ("settings", _) => Route::Settings,
            ("setup", _) => Route::Setup,
            ("oauth", id) => Route::OAuth(id.into()),
            _ => Route::Devices,
        }
    }
}

pub struct Pages {
    pub hub: WeakEntity<Hub>,
    pub at: Route,
    data: HashMap<String, Rc<Value>>,
    asked: HashMap<String, Instant>,
    inputs: HashMap<String, Entity<InputState>>,
    /// what is chosen on a page but the hub's to keep (a filter, a menu before its button)
    chosen: HashMap<String, String>,
    busy: HashSet<String>,
    /// where the rows of devices are, for a file dropped on one
    pub rows: Rc<std::cell::RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// the new link's code
    qr: Option<Arc<Image>>,
}

pub type Cx<'a> = Context<'a, Pages>;


impl Pages {
    pub fn new(at: Route, hub: WeakEntity<Hub>, window: &mut Window, cx: &mut Cx) -> Pages {
        cx.spawn_in(window, async move |this, cx| {
            while this.update_in(cx, |p: &mut Pages, window, cx| p.read(window, cx)).is_ok() {
                cx.background_executor().timer(Duration::from_millis(250)).await;
            }
        })
        .detach();
        Pages { hub, at, data: HashMap::new(), asked: HashMap::new(), inputs: HashMap::new(), chosen: HashMap::new(), busy: HashSet::new(), rows: Rc::default(), qr: None }
    }

    /// Opens a page in a dialog
    pub fn dialog(at: Route, title: impl Into<SharedString>, wide: f32, hub: WeakEntity<Hub>, window: &mut Window, cx: &mut App) {
        let (title, p) = (title.into(), cx.new(|cx| Pages::new(at, hub, window, cx)));
        window.open_dialog(cx, move |d, _, _| d.title(title.clone()).w(px(wide)).child(div().id("dialog-page").max_h(px(620.)).overflow_y_scroll().child(p.clone())));
    }

    pub fn go(&mut self, to: Route, window: &mut Window, cx: &mut Cx) {
        let _ = self.hub.update(cx, |h, cx| h.go(to, window, cx));
    }

    /// The device whose row is at `p`
    pub fn at_row(&self, p: Point<Pixels>) -> Option<String> {
        self.rows.borrow().iter().find(|(_, b)| b.contains(&p)).map(|(id, _)| id.clone())
    }

    /// What the page reads, and how often (ms)
    fn wants(&self) -> Vec<(String, u64)> {
        let w = |p: &str, ms| (p.to_string(), ms);
        match &self.at {
            Route::Devices => {
                let mut v = vec![w("/api/limits", 3000)];
                if self.val("/api/hub/state")["pools"] == true {
                    v.push(w("/api/hub/pools", 3000));
                }
                v.push(w("/api/hub/state", 3000));
                v
            }
            Route::Versions => vec![(format!("/api/hub/runtimes{}", if self.is("betas") { "?betas=1" } else { "" }), 1500)],
            Route::Pretranslate => vec![w("/api/hub/aot", 2000)],
            Route::Develop => vec![(format!("/api/hub/develop{}", if self.is("dev-log") { "?log=1" } else { "" }), 1500)],
            Route::Settings => vec![w("/api/hub/settings", 2000), w("/api/hub/account", 1500), w("/api/limits", 10_000), w("/api/urls", 3000), w("/api/hub/state", 5000)],
            Route::Setup => vec![w("/api/hub/setup", 2000), w("/api/hub/state", 5000)],
            Route::OAuth(id) => vec![(format!("/oauth/request/{id}"), 600_000)],
            Route::Add => vec![w("/api/hub/models", 3000)],
            Route::Xcode(_) => vec![w("/api/hub/account", 1500)],
            Route::Delete { build, .. } => vec![(format!("/api/hub/runtimes/plan?build={}", net::enc(build)), if self.val(&self.plan_path())["blocker"].is_null() { 3_600_000 } else { 4000 })],
            Route::Share(_) => vec![w("/api/links", 10_000), w("/api/mcp/sessions", 5000), w("/api/mcp/audit?n=12", 5000)],
        }
    }

    fn plan_path(&self) -> String {
        match &self.at { Route::Delete { build, .. } => format!("/api/hub/runtimes/plan?build={}", net::enc(build)), _ => String::new() }
    }

    fn read(&mut self, window: &mut Window, cx: &mut Cx) {
        for (path, ms) in self.wants() {
            if self.busy.contains(&path) || self.asked.get(&path).is_some_and(|t| t.elapsed() < Duration::from_millis(ms)) {
                continue;
            }
            self.busy.insert(path.clone());
            let t = net::request(path.clone(), None, cx);
            cx.spawn_in(window, async move |this, cx| {
                let r = t.await;
                let _ = this.update_in(cx, |p, window, cx| {
                    p.busy.remove(&path);
                    p.asked.insert(path.clone(), Instant::now());
                    let v = r.unwrap_or_else(|e| if p.data.contains_key(&path) { (*p.val(&path)).clone() } else { json!({"failed": e}) });
                    if *p.val(&path) != v {
                        p.took(&path, &v, window, cx);
                        p.data.insert(path, Rc::new(v));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// Something new was read: what follows from it
    fn took(&mut self, path: &str, v: &Value, window: &mut Window, cx: &mut Cx) {
        match path {
            "/api/hub/account" => self.account_took(v, window, cx),
            "/api/hub/setup" => self.setup_took(v, window, cx),
            _ => {}
        }
    }

    fn val(&self, path: &str) -> Rc<Value> {
        self.data.get(path).cloned().unwrap_or_default()
    }

    /// Reads `path` again now
    fn again(&mut self, path: &str) {
        self.asked.retain(|k, _| !k.starts_with(path));
    }

    /// Posts `body`; `done` gets the answer, a failure is told
    fn send(&mut self, path: impl Into<String>, body: Value, window: &mut Window, cx: &mut Cx, done: impl FnOnce(&mut Pages, Value, &mut Window, &mut Cx) + 'static) {
        let path: String = path.into();
        let key = format!("post {path}");
        self.busy.insert(key.clone());
        let t = net::request(path, Some(body), cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update_in(cx, |p, window, cx| {
                p.busy.remove(&key);
                match r { Ok(v) => done(p, v, window, cx), Err(e) => failed(e, window, cx) }
                p.asked.clear();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Posts `body`; tells `said` (or the hub's own message)
    fn post(&mut self, path: impl Into<String>, body: Value, said: impl Into<SharedString>, window: &mut Window, cx: &mut Cx) {
        let said: SharedString = said.into();
        self.send(path, body, window, cx, move |_, v, window, cx| {
            let m = v["message"].as_str().map(|m| SharedString::from(m.to_string())).unwrap_or(said);
            if !m.is_empty() {
                toast(m, window, cx);
            }
        });
    }

    fn sending(&self, path: &str) -> bool {
        self.busy.contains(&format!("post {path}"))
    }

    /// A choice of the page's own
    fn pick_of(&self, k: &str) -> String {
        self.chosen.get(k).cloned().unwrap_or_default()
    }

    fn choose(&mut self, k: &str, v: impl Into<String>, cx: &mut Cx) {
        self.chosen.insert(k.into(), v.into());
        cx.notify();
    }

    fn is(&self, k: &str) -> bool {
        self.chosen.get(k).is_some_and(|v| v == "1")
    }

    fn set(&mut self, k: &str, on: bool, cx: &mut Cx) {
        self.choose(k, if on { "1" } else { "" }, cx);
    }

    /// The text field `k`, made when it is first shown
    fn field(&mut self, k: &str, hint: &str, was: &str, window: &mut Window, cx: &mut Cx) -> Entity<InputState> {
        if let Some(i) = self.inputs.get(k) {
            return i.clone();
        }
        let i = cx.new(|cx| InputState::new(window, cx).placeholder(hint.to_string()).default_value(was.to_string()).masked(k == "acct-pw"));
        let key = k.to_string();
        cx.subscribe_in(&i, window, move |p, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => p.entered(&key, window, cx),
            InputEvent::Change => { p.typed_in(&key, window, cx); cx.notify() }
            _ => {}
        })
        .detach();
        self.inputs.insert(k.into(), i.clone());
        i
    }

    pub fn typed(&self, k: &str, cx: &App) -> String {
        self.inputs.get(k).map(|i| i.read(cx).value().trim().to_string()).unwrap_or_default()
    }

    pub fn fill(&mut self, k: &str, v: &str, window: &mut Window, cx: &mut Cx) {
        if let Some(i) = self.inputs.get(k) {
            i.update(cx, |i, cx| i.set_value(v.to_string(), window, cx));
        }
    }

    /// Enter in a field does what its button does
    fn entered(&mut self, k: &str, window: &mut Window, cx: &mut Cx) {
        match k {
            "acct-id" | "acct-pw" => self.login(self.is("xtool-form"), window, cx),
            "acct-code" => self.code(window, cx),
            "xip" => self.build_sdk(window, cx),
            "runtime" => self.use_runtime(window, cx),
            "xcode-file" => self.use_xcode(window, cx),
            "add-name" => self.add(window, cx),
            _ => {}
        }
    }

    fn typed_in(&mut self, k: &str, window: &mut Window, cx: &mut Cx) {
        if k == "acct-code" {
            self.code_typed(window, cx);
        }
    }

    /// A choice's handler
    fn on(&self, cx: &Cx, f: impl Fn(&mut Pages, &str, &mut Window, &mut Cx) + 'static) -> impl Fn(&str, &mut Window, &mut App) + 'static {
        let to = cx.entity().downgrade();
        move |v, window, cx| {
            let _ = to.update(cx, |p, cx| f(p, v, window, cx));
        }
    }

    /// A choice of the page's own
    fn chooses(&self, k: &'static str, cx: &Cx) -> impl Fn(&str, &mut Window, &mut App) + 'static {
        self.on(cx, move |p, v, _, cx| p.choose(k, v, cx))
    }

    fn owner(&self, cx: &App) -> bool {
        self.hub.upgrade().is_some_and(|h| h.read(cx).me.owner)
    }

    fn control(&self, cx: &App) -> bool {
        self.hub.upgrade().is_some_and(|h| h.read(cx).me.role == "control")
    }
}

// ---- pieces

/// A titled card of rows
fn section(title: &str, actions: Vec<AnyElement>, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
    let line = cx.theme().border;
    v_flex().w_full().gap_2()
        .when(!title.is_empty() || !actions.is_empty(), |d| d.child(h_flex().min_h_8().flex_wrap().gap_2().child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title.to_string())).child(div().flex_1()).children(actions)))
        .child(v_flex().w_full().rounded_lg().border_1().border_color(line).bg(cx.theme().background).overflow_hidden().children(rows.into_iter().enumerate().map(|(i, r)| div().w_full().when(i > 0, |d| d.border_t_1().border_color(line)).child(r))))
        .into_any_element()
}

/// A row of a card: an icon, what it is, a line about it, its buttons, what lies under it
#[derive(Default)]
struct Row {
    icon: &'static str,
    title: String,
    detail: String,
    about: String,
    tail: Vec<AnyElement>,
    below: Vec<AnyElement>,
}

impl Row {
    fn new(icon: &'static str, title: impl Into<String>, detail: impl Into<String>) -> Row {
        Row { icon, title: title.into(), detail: detail.into(), ..Default::default() }
    }
    fn about(mut self, s: impl Into<String>) -> Row {
        self.about = s.into();
        self
    }
    fn tail(mut self, e: impl IntoElement) -> Row {
        self.tail.push(e.into_any_element());
        self
    }
    fn below(mut self, e: impl IntoElement) -> Row {
        self.below.push(e.into_any_element());
        self
    }
    fn show(self, cx: &App) -> AnyElement {
        v_flex().px_4().py_2p5().gap_2()
            .child(h_flex().gap_3().flex_wrap()
                .when(!self.icon.is_empty(), |d| d.child(icon(self.icon).small().text_color(cx.theme().muted_foreground)))
                .child(tip(v_flex().id(SharedString::from(format!("row {}", self.title))).flex_1().min_w(px(120.)), self.about).child(div().text_sm().font_weight(FontWeight::MEDIUM).child(self.title)).when(!self.detail.is_empty(), |d| d.child(muted(self.detail, cx))))
                .child(h_flex().gap_2().flex_wrap().children(self.tail)))
            .children(self.below)
            .into_any_element()
    }
}

/// A setting: its name, its control
fn setting(label: &str, about: &str, control: impl IntoElement) -> AnyElement {
    div().px_4().py_2().child(row(label, about, h_flex().gap_2().flex_wrap().child(control))).into_any_element()
}

fn plain(s: impl Into<SharedString>, cx: &App) -> AnyElement {
    div().px_4().py_3().text_sm().text_color(cx.theme().muted_foreground).child(s.into()).into_any_element()
}

fn wrong(s: impl Into<SharedString>, cx: &App) -> Div {
    h_flex().gap_2().text_xs().text_color(cx.theme().danger).child(icon("circle-alert").xsmall()).child(div().flex_1().min_w_0().child(s.into()))
}

fn bar(id: &str, part: Option<f64>) -> Progress {
    let p = Progress::new(ElementId::Name(id.to_string().into())).small();
    match part { Some(x) => p.value((x * 100.0) as f32), None => p.loading(true) }
}

/// A page's button: an icon and a word
fn button(id: impl Into<SharedString>, name: &'static str, label: impl Into<SharedString>) -> Button {
    made(false, id, name, label)
}

/// The button of what is to be done next
fn main(id: impl Into<SharedString>, name: &'static str, label: impl Into<SharedString>) -> Button {
    made(true, id, name, label)
}

fn made(main: bool, id: impl Into<SharedString>, name: &'static str, label: impl Into<SharedString>) -> Button {
    let b = Button::new(ElementId::Name(id.into())).small().icon(icon(name)).label(label);
    if main { b.primary() } else { b.outline() }
}

fn text_input(i: &Entity<InputState>) -> Input {
    Input::new(i).small()
}

fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn gb(bytes: f64) -> String {
    if bytes >= 1e9 { format!("{:.1} GB", bytes / 1e9) } else { format!("{} MB", (bytes / 1e6).round()) }
}

/// What a download is doing, in a few words
pub fn fetching(f: &Value) -> String {
    match (f["phase"].as_str().unwrap_or(""), f["pct"].as_f64()) {
        ("downloading", Some(p)) => format!("Downloading · {}%", p.round()),
        ("decrypting", _) => "Decrypting…".into(),
        ("unpacking", _) => "Unpacking…".into(),
        ("downloading", _) => "Downloading…".into(),
        _ => "Asking Apple…".into(),
    }
}

impl Render for Pages {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let dialog = matches!(self.at, Route::Add | Route::Xcode(_) | Route::Delete { .. } | Route::Share(_));
        let (actions, body) = match self.at.clone() {
            Route::Devices => self.devices(window, cx),
            Route::Versions => self.versions(cx),
            Route::Pretranslate => self.pretranslate(window, cx),
            Route::Develop => self.develop(window, cx),
            Route::Settings => self.settings(window, cx),
            Route::Setup => self.setup(window, cx),
            Route::OAuth(id) => self.consent(&id, cx),
            Route::Add => (vec![], self.adding(window, cx)),
            Route::Xcode(_) => (vec![], self.xcode(window, cx)),
            Route::Delete { build, .. } => (vec![], self.deleting(&build, cx)),
            Route::Share(of) => (vec![], self.sharing(of, cx)),
        };
        let content = v_flex().w_full().gap_5()
            .when(!dialog, |d| d.child(h_flex().flex_wrap().gap_2().min_h_8().child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(self.at.title())).child(div().flex_1()).children(actions)))
            .children(body);
        if dialog {
            return content.into_any_element();
        }
        div().id("page").size_full().overflow_y_scroll().bg(cx.theme().background).child(div().mx_auto().w_full().max_w(px(if self.at == Route::Devices { 1100. } else { 820. })).p_6().child(content)).into_any_element()
    }
}
