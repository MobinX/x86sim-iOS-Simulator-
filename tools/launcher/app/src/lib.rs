//! x86Sim's app, one source for the desktop and the browser: the devices, a device's screen with its buttons and panels,
//! the hub's pages. It talks to the hub (`x86sim serve`) in both; net.rs, picture.rs and host.rs hold what differs.
#![recursion_limit = "256"]
pub mod assets;
mod device;
#[cfg(not(target_family = "wasm"))]
mod duo3d;
mod dialogs;
mod host;
mod input;
pub mod net;
mod pages;
mod panels;
mod picture;
mod screen;
#[cfg(test)]
mod tests;
mod ui;

use assets::icon;
use futures::StreamExt;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, button::{Button, ButtonVariants}, h_flex, input::{Input, InputEvent, InputState}, menu::{DropdownMenu, PopupMenuItem}, progress::Progress, v_flex};
use gpui_kit::{base::TestSupportExt, prelude::*, *};
use pages::{Pages, Route};
use panels::Panels;
use screen::{Screen, Told, Wanted};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use ui::*;
use x86sim_hubapi::{HubState, Me, Phone, PhoneList};

/// A device that is open: its screen, its panels, the paired device's screen beside it
struct Page {
    screen: Entity<Screen>,
    panels: Entity<Panels>,
    peer: Option<Entity<Screen>>,
}

pub struct Hub {
    pub me: Me,
    pub phones: Vec<Phone>,
    /// the list was read once
    pub loaded: bool,
    /// the owner's: what runs, updates, settings
    state: Option<HubState>,
    /// the hub doesn't answer: why
    lost: Option<String>,
    page: Option<Page>,
    /// the page shown while no device is open
    pages: Entity<Pages>,
    /// opened without an address: a new machine sees the setup first
    first_steps: bool,
    /// the device to open once the list has it
    pub want: Option<String>,
    /// devices in a window of their own
    own: HashMap<String, AnyWindowHandle>,
    /// a phone's window shows the panels in place of the screen
    side: bool,
    /// a phone's window shows the sidebar in place of the page
    nav: bool,
    /// a device in a window of its own
    alone: bool,
    /// the first window, where this one's device goes back to
    first: Option<(WeakEntity<Hub>, AnyWindowHandle)>,
    /// an app on its way to a device: what is said of it, how far (0 to 1)
    sent: Option<(String, f64)>,
    /// the owner's token, asked where a page has none
    token: Option<Entity<InputState>>,
}

/// Tells what came of `t`, when it says anything
fn tell_app(t: Task<Result<String, String>>, window: &mut Window, cx: &mut App) {
    window.spawn(cx, async move |cx| {
        let r = t.await;
        let _ = cx.update(|window, cx| match r { Ok(s) if s.is_empty() => {} Ok(s) => toast(s, window, cx), Err(e) => failed(e, window, cx) });
    })
    .detach();
}

fn tell<T>(t: Task<Result<String, String>>, window: &mut Window, cx: &mut Context<T>) {
    tell_app(t, window, cx);
}

impl Hub {
    fn new(at: &str, alone: bool, window: &mut Window, cx: &mut Context<Self>) -> Hub {
        cx.spawn_in(window, async move |this, cx| {
            let mut idle = 0;
            loop {
                // a hidden tab asks every 30 s: each answer is a look at every process of the machine
                if host::hidden() && idle < 20 {
                    idle += 1;
                } else {
                    idle = 0;
                    let Ok((me, list, state)) = this.update(cx, |h, cx| (net::request("/api/me".into(), None, cx), net::request("/api/phones".into(), None, cx), net::request(format!("/api/hub/state?after={}", h.state.as_ref().map_or(0, |s| s.n)), None, cx))) else { return };
                    let (me, list, state) = (me.await, list.await, state.await);
                    if this.update_in(cx, |h: &mut Hub, window, cx| { h.took_state(state.ok(), window, cx); h.read(me, list, window, cx) }).is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
        })
        .detach();
        // the browser: Back and Forward, and app files dropped on the page
        let mut said = host::events();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(e) = said.next().await {
                let _ = this.update_in(cx, |h: &mut Hub, window, cx| match e {
                    host::Said::At(hash) => h.goes_to(&hash, window, cx),
                    host::Said::Dropped(x, y, app) => h.dropped(point(px(x), px(y)), app, window, cx),
                });
            }
        })
        .detach();
        let (me, want) = (cx.weak_entity(), at.strip_prefix("#/phone/").map(net::dec));
        let (first, at) = (matches!(at, "" | "#/"), Route::of(at));
        let pages = cx.new(|cx| Pages::new(at, me, window, cx));
        Hub { me: Me::default(), phones: vec![], loaded: false, state: None, lost: None, page: None, pages, first_steps: first, want, own: HashMap::new(), side: false, nav: false, alone, first: None, sent: None, token: None }
    }

    /// The owner's state of the hub: the look, its messages, the first steps
    fn took_state(&mut self, v: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let s: Option<HubState> = v.and_then(|v| serde_json::from_value(v).ok());
        // light or dark, as the hub's settings say (or as the system is)
        let mode = match s.as_ref().map(|s| s.hub.appearance.as_str()) {
            Some("dark") => component::ThemeMode::Dark,
            Some("light") => component::ThemeMode::Light,
            _ => window.appearance().into(),
        };
        if cx.theme().mode != mode {
            component::Theme::change(mode, Some(window), cx);
            #[cfg(target_family = "wasm")]
            component::Theme::update(cx, |t| t.font_family = "Inter Variable".into());
        }
        let Some(s) = s else { return };
        match &self.state {
            // another version's hub took over (an update's Restart): its page, not this one
            Some(was) if was.update.version != s.update.version => host::reload(),
            Some(_) if !self.alone => for m in &s.messages {
                toast(m.text.clone(), window, cx);
            },
            None if s.setup_needed && self.first_steps && self.page.is_none() => self.go(Route::Setup, window, cx),
            _ => {}
        }
        self.state = Some(s);
    }

    fn read(&mut self, me: Result<Value, String>, list: Result<Value, String>, window: &mut Window, cx: &mut Context<Self>) {
        match (me, list) {
            (Ok(me), Ok(list)) => {
                self.me = serde_json::from_value(me).unwrap_or_default();
                let phones = serde_json::from_value::<PhoneList>(list).unwrap_or_default().phones;
                // Settings › Open a device when it starts; a link to one device opens it
                if self.state.as_ref().is_some_and(|s| s.hub.open_on_start) && self.page.is_none() && self.pages.read(cx).at == Route::Devices {
                    let began = |p: &&Phone| p.state == "starting" && self.phones.iter().any(|o| o.id == p.id && o.state == "off");
                    self.want = phones.iter().find(began).map(|p| p.id.clone()).or(self.want.take());
                }
                if !self.loaded && self.want.is_none() {
                    self.want = self.me.phone.clone();
                }
                (self.phones, self.loaded, self.lost) = (phones, true, None);
            }
            (Err(e), _) | (_, Err(e)) => {
                if e.starts_with("a token is needed") && self.token.is_none() {
                    let t = cx.new(|cx| InputState::new(window, cx).placeholder("Owner token").masked(true));
                    cx.subscribe(&t, |h, _, e: &InputEvent, cx| if let InputEvent::PressEnter { .. } = e { h.sign_in(cx) }).detach();
                    self.token = Some(t);
                }
                self.lost = Some(e)
            }
        }
        if let Some(w) = &self.want
            && let Some(id) = self.phones.iter().find(|p| p.id == *w || p.name == *w).map(|p| p.id.clone())
        {
            self.open(id, window, cx);
        }
        self.follow(window, cx);
        cx.notify();
    }

    fn sign_in(&mut self, cx: &mut Context<Self>) {
        let t = self.token.as_ref().map(|t| t.read(cx).value().trim().to_string()).unwrap_or_default();
        if !t.is_empty() {
            host::sign_in(&t);
        }
    }

    /// Shows a page (links in a dialog)
    pub fn go(&mut self, to: Route, window: &mut Window, cx: &mut Context<Self>) {
        if let Route::Share(_) = to {
            return Pages::dialog(to, "Share", 600., cx.weak_entity(), window, cx);
        }
        (self.page, self.want, self.nav) = (None, None, false);
        host::set_hash(&to.hash());
        window.set_window_title(&format!("{} · x86Sim", to.title()));
        if self.pages.read(cx).at != to {
            let hub = cx.weak_entity();
            self.pages = cx.new(|cx| Pages::new(to, hub, window, cx));
        }
        cx.notify();
    }

    /// The browser's address changed: Back, Forward, a link
    fn goes_to(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        match hash.strip_prefix("#/phone/") {
            Some(id) => self.open(net::dec(id), window, cx),
            None => self.go(Route::of(hash), window, cx),
        }
    }

    /// An app file dropped at `at`: for the open device, or the one whose row it is
    pub fn dropped(&mut self, at: Point<Pixels>, app: host::Picked, window: &mut Window, cx: &mut Context<Self>) {
        let id = match &self.page { Some(p) => Some(p.screen.read(cx).id.clone()), None => self.pages.read(cx).at_row(at) };
        if let Some(id) = id.filter(|_| self.me.owner) {
            self.install(id, app, window, cx);
        }
    }

    /// Asks for an app and installs it
    pub fn pick_app(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let t = host::pick_app(cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Some(a) = t.await {
                let _ = this.update_in(cx, |h, window, cx| h.install(id, a, window, cx));
            }
        })
        .detach();
    }

    fn install(&mut self, id: String, app: host::Picked, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(p), what) = (self.phones.iter().find(|p| p.id == id), app.name()) else { return };
        if p.state != "running" {
            return failed(format!("Start {} first", p.name), window, cx);
        }
        if !["ipa", "zip", "app", "xcarchive"].iter().any(|x| what.to_lowercase().ends_with(&format!(".{x}"))) {
            return failed(format!("{what} is not an .app, .ipa or .xcarchive"), window, cx);
        }
        let line = format!("Installing {what} on {}", p.name);
        self.sent = Some((line.clone(), 0.0));
        let (tx, mut parts) = futures::channel::mpsc::unbounded::<f64>();
        let t = host::install(format!("/api/phones/{}/install", net::enc(&id)), app, tx, cx);
        cx.spawn(async move |this, cx| {
            while let Some(x) = parts.next().await {
                let _ = this.update(cx, |h, cx| { h.sent = h.sent.take().map(|s| (s.0, x)); cx.notify() });
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update_in(cx, |h, window, cx| {
                h.sent = None;
                match r { Ok(r) => toast(r["message"].as_str().unwrap_or("Installed").to_string(), window, cx), Err(e) => failed(e, window, cx) }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The open screens take what the list says of their devices; the paired device comes and goes
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let peer = self.phone(cx).and_then(|p| p.pair.as_ref()?.peer.clone()).filter(|id| self.phones.iter().any(|p| p.id == *id));
        let Some(page) = &self.page else { return };
        if page.peer.as_ref().map(|s| s.read(cx).id.clone()) != peer {
            let s = peer.map(|id| self.screen(id, true, window, cx));
            self.page.as_mut().unwrap().peer = s;
        }
        let page = self.page.as_ref().unwrap();
        for s in std::iter::once(&page.screen).chain(&page.peer) {
            s.update(cx, |s, cx| if let Some(p) = self.phones.iter().find(|p| p.id == s.id) {
                s.can_start = self.me.role == "control";
                s.set_phone(p, cx)
            });
        }
    }

    fn screen(&self, id: String, small: bool, window: &mut Window, cx: &mut Context<Self>) -> Entity<Screen> {
        let s = cx.new(|cx| Screen::new(id, small, window, cx));
        cx.subscribe_in(&s, window, |_, _, t: &Told, window, cx| failed(t.0.clone(), window, cx)).detach();
        cx.subscribe_in(&s, window, |h, s, _: &Wanted, window, cx| {
            let Some(p) = h.phones.iter().find(|p| p.id == s.read(cx).id).cloned() else { return };
            if p.installed { h.power(&p, "start", window, cx) } else { h.fetch(&p, window, cx) }
        })
        .detach();
        s
    }

    pub fn open(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.page.as_ref().is_some_and(|p| p.screen.read(cx).id == id) {
            return;
        }
        // a device in a window of its own: that one comes forward
        if let Some(w) = self.own.get(&id) {
            if w.update(cx, |_, window, _| window.activate_window()).is_ok() {
                return;
            }
            self.own.remove(&id);
        }
        let at = format!("#/phone/{}", net::enc(&id));
        if let Some(p) = self.phones.iter().find(|p| p.id == id) {
            window.set_window_title(&format!("{} · x86Sim", p.name));
        }
        let s = self.screen(id.clone(), false, window, cx);
        // (its buttons show its state)
        cx.observe(&s, |_, _, cx| cx.notify()).detach();
        let (hub, screen) = (cx.weak_entity(), s.clone());
        let panels = cx.new(|cx| Panels::new(id, hub, screen, window, cx));
        self.page = Some(Page { screen: s, panels, peer: None });
        if !self.alone {
            host::set_hash(&at);
        }
        (self.side, self.nav, self.want) = (false, false, None);
        self.follow(window, cx);
        cx.notify();
    }

    /// The open device closes; the page under it is back
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.page.take().is_some() && !self.alone {
            host::set_hash(&self.pages.read(cx).at.hash());
        }
        cx.notify();
    }

    pub fn phone(&self, cx: &App) -> Option<&Phone> {
        let id = &self.page.as_ref()?.screen.read(cx).id;
        self.phones.iter().find(|p| p.id == *id)
    }

    /// The device's screen and buttons in a window of their own; the page here closes
    pub fn detach(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_family = "wasm")]
        {
            let _ = window;
            if host::new_window(&format!("#/float/{}", net::enc(&id))) {
                self.close(cx);
            }
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let (title, wide) = self.phones.iter().find(|p| p.id == id).map(|p| (p.name.clone(), matches!(p.platform.as_str(), "tvos" | "xros" | "macos"))).unwrap_or_default();
            let (id2, first) = (id.clone(), (cx.weak_entity(), window.window_handle()));
            let options = window_options(if wide { size(px(1100.), px(680.)) } else { size(px(480.), px(880.)) }, cx);
            let opened = cx.open_window(options, move |window, cx| {
                window.set_window_title(&title);
                let own = cx.new(|cx| Own::new(id2, window, cx));
                own.read(cx).hub.clone().update(cx, |h, _| h.first = Some(first));
                cx.new(|cx| root(own, window, cx))
            });
            cx.spawn(async move |this, cx| {
                if let Ok(w) = opened.await {
                    let _ = this.update(cx, |h, cx| {
                        h.own.insert(id, w.into());
                        h.close(cx);
                    });
                }
            })
            .detach();
        }
    }

    /// The device goes back into the first window; this one closes
    pub fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.page.as_ref().map(|p| p.screen.read(cx).id.clone()) else { return };
        #[cfg(target_family = "wasm")]
        host::back_to(&format!("#/phone/{}", net::enc(&id)));
        if let Some((hub, w)) = self.first.take() {
            let _ = w.update(cx, |_, window, cx| { window.activate_window(); let _ = hub.update(cx, |h, cx| { h.own.remove(&id); h.open(id, window, cx) }); });
        }
        window.remove_window();
    }

    /// Asks the hub for something and tells what it answers
    pub fn ask(&mut self, path: String, body: Value, said: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let (t, said) = (net::request(path, Some(body), cx), said.into());
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            let _ = this.update_in(cx, |_, window, cx| match r { Ok(r) => { let m = r["message"].as_str().map(|m| m.to_string().into()).unwrap_or(said); if !m.is_empty() { toast(m, window, cx) } } Err(e) => failed(e, window, cx) });
        })
        .detach();
    }

    /// Downloads a device's version
    fn fetch(&mut self, p: &Phone, window: &mut Window, cx: &mut Context<Self>) {
        self.ask("/api/hub/runtimes/fetch".into(), json!({"build": p.build, "label": p.os}), "", window, cx);
    }

    /// Start, stop, pause, take over ... a device
    pub fn power(&mut self, p: &Phone, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        let word = match what { "start" => "Starting", "stop" => "Stopping", "pause" => "Paused", "resume" => "Resumed", "take-over" => "Took over", "hand-back" => "Handed back", "park" => "Parked", "unpark" => "Took back", "keep" => "Keeping", "unkeep" => "No longer keeping", _ => "Restarting" };
        self.ask(format!("/api/phones/{}/{what}", net::enc(&p.id)), json!({}), format!("{word} {}", p.name), window, cx);
    }

    /// Asks the hub for an update's next step
    fn update_step(&self, id: &'static str, name: &'static str, label: String, what: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(id).small().primary().w_full().icon(icon(name)).label(label).on_click(cx.listener(move |h, _, window, cx| h.ask(format!("/api/hub/update/{what}"), json!({}), if what == "restart" { "Restarting x86Sim…" } else { "" }, window, cx)))
    }

    /// The pages (the owner's), the devices, what runs
    fn sidebar(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.page.as_ref().map(|p| p.screen.read(cx).id.clone());
        let at = open.is_none().then(|| self.pages.read(cx).at.clone());
        let t = cx.theme();
        let (dot_on, dot_off, dim, over, line) = (t.success, t.border, t.muted_foreground, t.accent, t.border);
        let aot = self.state.as_ref().is_some_and(|s| s.aot.building);
        let nav = |to: Route, name: &'static str, note: String, cx: &mut Context<Self>| {
            h_flex().id(to.title()).h_8().px_2().gap_2().flex_none().rounded_md().text_sm().cursor_pointer().when(at.as_ref() == Some(&to), |d| d.bg(over).font_weight(FontWeight::MEDIUM)).hover(|d| d.bg(over))
                .child(icon(name).small()).child(div().flex_1().child(to.title())).child(muted(note, cx))
                .on_click(cx.listener(move |h, _, window, cx| {
                    let to = if let Route::Share(_) = to { Route::Share(h.page.as_ref().map(|p| p.screen.read(cx).id.clone())) } else { to.clone() };
                    h.go(to, window, cx)
                })).test_support()
        };
        let n = self.phones.len();
        let mut top = vec![nav(Route::Devices, "layout-grid", if n > 0 { n.to_string() } else { String::new() }, cx)];
        let mut foot = vec![];
        if self.me.owner {
            top.push(nav(Route::Develop, "hammer", String::new(), cx));
            top.push(nav(Route::Versions, "download", String::new(), cx));
            top.push(nav(Route::Pretranslate, "zap", if aot { "•".into() } else { String::new() }, cx));
            foot.extend([nav(Route::Share(None), "share-2", String::new(), cx), nav(Route::Setup, "wrench", String::new(), cx), nav(Route::Settings, "settings-2", String::new(), cx)]);
        }
        let mut news: Vec<AnyElement> = vec![];
        if let Some(s) = self.state.as_ref() {
            let (u, tag) = (&s.update, s.update.release.as_ref().map(|r| r.tag.clone()).unwrap_or_default());
            match u.phase.as_str() {
                "available" if u.check => news.push(self.update_step("update", "download", format!("Update to {tag}"), "download", cx).into_any_element()),
                "downloading" => news.push(v_flex().gap_1().child(muted(format!("Downloading {tag}"), cx)).child(Progress::new("update-bar").small().value(u.progress.unwrap_or(0.0) as f32 * 100.0)).into_any_element()),
                "ready" => news.push(self.update_step("update", "refresh-cw", format!("Restart for {tag}"), "restart", cx).tooltip("Running devices keep running").into_any_element()),
                _ => {}
            }
            if aot {
                let p = s.aot.progress.clone().unwrap_or_default();
                let of = num(&p["chunks_total"]);
                news.push(muted(if of > 0.0 { format!("Pre-translating · {}%", (num(&p["chunks_done"]) / of * 100.0).round()) } else { "Pre-translating".into() }, cx).into_any_element());
            }
            news.push(muted(if s.running > 0 { format!("{} running · {}", s.running, mem(s.memory_mb)) } else { "Nothing running".into() }, cx).into_any_element());
        } else if !self.me.role.is_empty() {
            news.push(muted(if self.me.role == "control" { "Watch and drive" } else { "Watch only" }, cx).into_any_element());
        }
        v_flex().when_else(narrow, |d| d.w_full(), |d| d.w(px(224.)).flex_none()).h_full().bg(cx.theme().sidebar).border_r_1().border_color(line).p_2().gap_1()
            .child(h_flex().h_8().px_2().font_weight(FontWeight::SEMIBOLD).child(div().flex_1().child("x86Sim")).when(narrow && self.nav, |d| d.child(tool("nav-close", "x", "Close").on_click(cx.listener(|h, _, _, cx| { h.nav = false; cx.notify() })))))
            .child(v_flex().gap_0p5().children(top))
            .child(div().my_1().border_t_1().border_color(line))
            .child(v_flex().id("devices").flex_1().min_h_0().overflow_y_scroll().gap_0p5().children(self.phones.iter().map(|p| {
                let id = p.id.clone();
                h_flex().id(SharedString::from(p.id.clone())).h_10().px_2().gap_2().flex_none().rounded_md().cursor_pointer()
                    .when(open.as_ref() == Some(&p.id), |d| d.bg(over)).hover(|d| d.bg(over))
                    .child(icon(match p.kind() { "tv" => "tv", "watch" => "watch", "vision" => "eye", "ipad" => "tablet", _ => "smartphone" }).small())
                    .child(v_flex().flex_1().min_w_0().child(div().text_sm().truncate().child(p.name.clone())).child(div().text_xs().text_color(dim).truncate().child(format!("{} · {}", p.model, p.os))))
                    .child(div().size_2().flex_none().rounded_full().bg(if p.live() { dot_on } else { dot_off }))
                    .on_click(cx.listener(move |h, _, window, cx| h.open(id.clone(), window, cx)))
            })))
            .when(!foot.is_empty(), |d| d.child(div().my_1().border_t_1().border_color(line)).child(v_flex().gap_0p5().children(foot)))
            .child(v_flex().px_2().pt_1().gap_2().children(news))
            .children(self.lost.clone().map(|e| div().p_2().text_xs().text_color(cx.theme().danger).child(e)))
    }

    /// Nothing to show yet: the hub doesn't answer, or wants to know who this is
    fn stranger(&self, cx: &mut Context<Self>) -> AnyElement {
        let why = self.lost.clone().unwrap_or("Connecting…".into());
        v_flex().size_full().items_center().justify_center().gap_3().p_8().bg(cx.theme().background)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(if self.token.is_some() { "Sign in" } else { "x86Sim" })).child(muted(why, cx))
            .children(self.token.as_ref().filter(|_| cfg!(target_family = "wasm")).map(|t| h_flex().gap_2().child(div().w(px(240.)).child(Input::new(t).small())).child(Button::new("sign-in").small().primary().icon(icon("log-in")).label("Sign in").on_click(cx.listener(|h, _, _, cx| h.sign_in(cx))))))
            .into_any_element()
    }

    fn header(&self, p: &Phone, narrow: bool, tight: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (running, off) = (p.state == "running", !p.live() && p.state != "stopping");
        let b = |main: bool, id: &'static str, name: &'static str, label: String, about: String| Button::new(id).small().icon(icon(name)).map(|b| if main { b.primary() } else { b.outline() }).map(|b| if narrow { b.tooltip(label) } else { b.label(label).when(!about.is_empty(), |b| b.tooltip(about)) });
        let act = |main: bool, what: &'static str, name: &'static str, label: &str, about: &str, cx: &mut Context<Self>| { let p = p.clone(); b(main, what, name, label.into(), about.into()).on_click(cx.listener(move |h, _, window, cx| h.power(&p, what, window, cx))) };
        let control = self.me.role == "control";
        let pending = p.pair_pending && self.me.phone.is_none();
        let main = if off && !p.installed {
            let p2 = p.clone();
            let label = p.fetch.as_ref().map_or_else(|| format!("Get {}", p.os), |f| pages::fetching(&json!(f)));
            b(true, "get", "download", label, "Download its version to this computer".into()).disabled(p.fetch.is_some()).on_click(cx.listener(move |h, _, window, cx| h.fetch(&p2, window, cx)))
        } else if off {
            act(true, "start", "play", "Start", "", cx)
        } else {
            act(false, "stop", "square", "Stop", "Shut this device down; its apps and data are kept", cx).disabled(p.state == "stopping")
        };
        let again = p.needs_restart || pending;
        let p2 = p.clone();
        let restart = b(again, "restart", "refresh-cw", if again { "Restart to apply".into() } else { "Restart".into() }, if pending { "Pairing changed since this device started" } else if again { "Settings changed since this device started" } else { "Stop and start again" }.into())
            .on_click(cx.listener(move |h, _, window, cx| if pending { h.ask(format!("/api/phones/{}/pair_apply", net::enc(&p2.id)), json!({}), "Restarting…", window, cx) } else { h.power(&p2, "restart", window, cx) }));
        let (hub, p3, owner) = (cx.entity(), p.clone(), self.me.owner);
        let side = self.side;
        h_flex().h_12().flex_none().px_4().gap_2().bg(cx.theme().background).border_b_1().border_color(cx.theme().border)
            .when(narrow, |d| d.px_2().child(tool("back", "chevron-left", "Devices").on_click(cx.listener(|h, _, _, cx| h.close(cx)))))
            .child(div().text_sm().truncate().font_weight(FontWeight::SEMIBOLD).child(p.name.clone()))
            .when(!narrow, |d| d.child(div().text_xs().text_color(cx.theme().muted_foreground).truncate().child(format!("{} · {}", p.model, p.os)))
                .child(badge(match p.state.as_str() { "running" => "success", "failed" => "error", _ => "" }, p.shown_state()))
                .when(p.taken_over, |d| d.child(badge("info", if control { "You have control" } else { "Taken over" }))))
            .child(div().flex_1())
            .when(control, |d| d
                .when(running, |d| d
                    .child(if p.taken_over { act(true, "hand-back", "hand", "Hand back", "Let agents act on it again", cx) } else { act(false, "take-over", "hand", "Take over", "Agents can only look at it until you hand it back", cx) })
                    .child(restart)
                    .child(if p.paused { act(false, "resume", "play", "Resume", "Let it run on where it was", cx) } else { act(false, "pause", "pause", "Pause", "Freeze it: no CPU, its memory kept", cx) }))
                .child(main))
            .when(tight, |d| d.child(tool("side", "panel-right", if side && narrow { "Screen" } else { "Panels" }).on_click(cx.listener(|h, _, _, cx| { h.side = !h.side; cx.notify() }))))
            .when(owner, |d| d.child(tool("device-more", "ellipsis", "More").dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, f: fn(Phone, Entity<Hub>, &mut Window, &mut App)| { let (h, p) = (hub.clone(), p3.clone()); PopupMenuItem::new(label).on_click(move |_, window, cx| f(p.clone(), h.clone(), window, cx)) };
                menu.item(item("Rename…", dialogs::rename)).item(item("Clone…", dialogs::clone).disabled(!off)).separator()
                    .item(item("Erase…", dialogs::erase).disabled(!off)).item(item("Remove…", dialogs::remove).danger().disabled(!off || p3.default))
            })))
    }

    /// The paired device beside the screen, at the same scale (points of the device a pixel)
    fn peer(&self, page: &Page, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let s = page.peer.clone()?;
        let p = self.phones.iter().find(|p| p.id == s.read(cx).id)?.clone();
        let [w, h] = p.pt[..] else { return None };
        let k = page.screen.read(cx).scale_of().unwrap_or(0.6).clamp(0.2, 1.2);
        let id = p.id.clone();
        Some(v_flex().flex_none().gap_1p5().items_center()
            .child(div().id("peer-name").text_xs().font_weight(FontWeight::MEDIUM).cursor_pointer().child(p.name.clone()).on_click(cx.listener(move |h, _, window, cx| h.open(id.clone(), window, cx))))
            .child(div().w(px(w as f32 * k + 12.)).h(px(h as f32 * k + 12.)).child(s.clone()))
            .when(self.me.role == "control", |d| d.child(h_flex().gap_0p5().children(device::pair_buttons(&p, &s, cx)))))
    }

    fn stage(&self, page: &Page, narrow: bool, own: bool, cx: &mut Context<Self>) -> AnyElement {
        let control = self.me.role == "control";
        let phone = { let id = &page.screen.read(cx).id; self.phones.iter().find(|p| p.id == *id).cloned() };
        let first = page.peer.as_ref().is_some_and(|s| s.read(cx).platform() == "watchos");
        let peer = if narrow { None } else { self.peer(page, cx).map(|p| p.into_any_element()) };
        let (before, after) = if first { (peer, None) } else { (None, peer) };
        let left = page.screen.read(cx).edge() + px(12.);
        let did = page.screen.read(cx).did.clone().filter(|d| d.0.elapsed() < Duration::from_secs(4)).map(|d| d.1);
        let tools = device::tools(&page.screen, phone.as_ref(), control, narrow, own, cx);
        let begins = page.screen.read(cx).stage.clone();
        // (in the browser the ground is the page's own, under the picture: picture.rs)
        let stage = h_flex().flex_1().min_h_0().min_w_0().w_full().relative().when(cfg!(not(target_family = "wasm")), |d| d.bg(cx.theme().muted))
            .child(canvas(move |b, _, _| begins.set(b.origin.x), |_, _, _, _| ()).absolute().size_full())
            .children(before.map(|p| div().pl_4().child(p)))
            // the tools stand right beside the picture, in the room left for them
            .child(h_flex().flex_1().min_w_0().h_full().relative().child(div().flex_1().min_w_0().h_full().child(page.screen.clone())).when(!narrow, |d| d.child(div().w(px(60.)).flex_none())))
            .children(after.map(|p| div().pr_2().child(p)))
            .children(did.map(|d| h_flex().absolute().left_2().bottom_2().gap_1p5().px_2().py_1().rounded_md().bg(rgb(0x18181b)).text_color(white()).text_xs().child(icon("bot").xsmall()).child(d)));
        if narrow { v_flex().size_full().child(stage).child(tools).into_any_element() } else { stage.h_full().child(div().absolute().top_0().bottom_0().left(left).child(tools)).into_any_element() }
    }
}

impl Render for Hub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.me.role.is_empty() {
            return self.stranger(cx);
        }
        // a phone's window shows the pages or a device, its buttons in rows below the screen
        let wide = window.viewport_size().width;
        let narrow = wide < px(760.);
        let phone = self.phone(cx).cloned();
        let (back, line) = (cx.theme().background, cx.theme().border);
        // no ground of its own: in the browser the device's picture lies under the app (picture.rs)
        h_flex().size_full().relative().items_start().text_color(cx.theme().foreground)
            .on_drop(cx.listener(|h, p: &ExternalPaths, window, cx| if let Some(a) = host::Picked::of(p) { h.dropped(window.mouse_position(), a, window, cx) }))
            .when(!narrow || self.nav, |d| d.child(self.sidebar(narrow, cx)))
            .map(|d| match (&self.page, phone) {
                _ if narrow && self.nav => d,
                (Some(page), Some(p)) => {
                    let side = (!narrow && wide >= px(1100.)) || self.side;
                    let panels = side.then(|| div().h_full().when_else(narrow, |d| d.w_full(), |d| d.w(px(352.)).flex_none().border_l_1().border_color(line)).child(page.panels.clone()));
                    let stage = (!narrow || !self.side).then(|| self.stage(page, narrow, false, cx));
                    d.child(v_flex().flex_1().min_w_0().h_full().child(self.header(&p, narrow, wide < px(1100.), cx)).child(h_flex().flex_1().min_h_0().w_full().items_start().children(stage.map(|s| div().flex_1().min_w_0().h_full().child(s))).children(panels)))
                }
                _ => d.child(v_flex().flex_1().min_w_0().h_full()
                    .when(narrow, |d| d.child(h_flex().h_12().flex_none().px_2().gap_2().bg(back).border_b_1().border_color(line).child(tool("nav", "menu", "Pages and devices").on_click(cx.listener(|h, _, _, cx| { h.nav = true; cx.notify() }))).child(div().font_weight(FontWeight::SEMIBOLD).child("x86Sim"))))
                    .child(div().flex_1().min_h_0().w_full().child(self.pages.clone()))),
            })
            .children(self.sent.as_ref().map(|(s, x)| v_flex().absolute().right_4().bottom_4().w(px(280.)).p_3().gap_2().rounded_lg().shadow_md().border_1().border_color(line).bg(back).text_sm().child(div().truncate().child(s.clone())).child(Progress::new("sent").small().map(|p| if *x > 0.0 && *x < 1.0 { p.value(*x as f32 * 100.0) } else { p.loading(true) }))))
            .into_any_element()
    }
}

/// A device in a window of its own: its screen, pair and buttons. It has a hub of its own (its own list, its own page),
/// so it lives when the first window closes.
struct Own {
    hub: Entity<Hub>,
}

impl Own {
    fn new(id: String, window: &mut Window, cx: &mut Context<Self>) -> Own {
        let hub = cx.new(|cx| Hub::new(&format!("#/phone/{}", net::enc(&id)), true, window, cx));
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        Own { hub }
    }
}

impl Render for Own {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage = self.hub.update(cx, |h, cx| h.page.take().map(|p| { let s = h.stage(&p, false, true, cx); h.page = Some(p); s }));
        div().size_full().text_color(cx.theme().foreground).children(stage)
            .on_drop(cx.listener(|o, p: &ExternalPaths, window, cx| if let Some(a) = host::Picked::of(p) { o.hub.update(cx, |h, cx| h.dropped(window.mouse_position(), a, window, cx)) }))
    }
}

fn root(view: impl Into<AnyView>, window: &mut Window, cx: &mut Context<base::Root>) -> base::Root {
    let root = base::Root::new(view, window, cx);
    if cfg!(target_family = "wasm") { root.bg(transparent_black()) } else { root }
}

fn window_options(size: Size<Pixels>, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size, cx)),
        window_background: if cfg!(target_family = "wasm") { WindowBackgroundAppearance::Transparent } else { WindowBackgroundAppearance::Opaque },
        app_id: Some("x86sim".into()),
        ..Default::default()
    }
}

/// `at`: where it opens, as the browser's address has it: a page, `#/phone/ID`, `#/float/ID` (the device alone)
pub fn run(app: Application, at: String) {
    app.run(move |cx| {
        gpui_kit::init(cx);
        #[cfg(target_family = "wasm")]
        {
            let _ = cx.text_system().add_fonts([&include_bytes!("../fonts/Inter-Regular.ttf")[..], include_bytes!("../fonts/Inter-Medium.ttf"), include_bytes!("../fonts/Inter-SemiBold.ttf")].map(std::borrow::Cow::Borrowed).to_vec());
            component::Theme::update(cx, |t| t.font_family = "Inter Variable".into());
        }
        let opened = cx.open_window(window_options(size(px(1440.), px(900.)), cx), move |window, cx| {
            window.set_window_title("x86Sim");
            if let Some(id) = at.strip_prefix("#/float/") {
                let own = cx.new(|cx| Own::new(net::dec(id), window, cx));
                return cx.new(|cx| root(own, window, cx));
            }
            let hub = cx.new(|cx| Hub::new(&at, false, window, cx));
            cx.new(|cx| root(hub, window, cx))
        });
        cx.spawn(async move |_| if let Err(e) = opened.await {
            // no display, no driver to draw with: x86sim open goes on with a browser (core share/app.rs)
            #[cfg(not(target_family = "wasm"))]
            {
                eprintln!("x86sim-app: {e:#}");
                std::process::exit(1);
            }
            #[cfg(target_family = "wasm")]
            panic!("{e:#}");
        })
        .detach();
    });
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    platform::web_init();
    run(gpui_kit::application().with_assets(assets::Icons), host::hash());
}
