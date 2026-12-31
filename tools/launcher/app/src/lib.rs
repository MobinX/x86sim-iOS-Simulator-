//! x86Sim's app, one source for the desktop and the browser: the devices, a device's screen with its buttons and panels.
//! It talks to the hub (`x86sim serve`) in both; net.rs, picture.rs and host.rs hold what differs.
#![recursion_limit = "256"]
pub mod assets;
mod device;
mod dialogs;
mod host;
mod input;
pub mod net;
mod panels;
mod picture;
mod screen;
mod ui;

use assets::icon;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, button::{Button, ButtonVariants}, h_flex, menu::{DropdownMenu, PopupMenuItem}, v_flex};
use gpui_kit::{prelude::*, *};
use panels::Panels;
use screen::{Screen, Told, Wanted};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;
use ui::*;
use x86sim_hubapi::{Me, Phone, PhoneList};

/// A device that is open: its screen, its panels, the paired device's screen beside it
struct Page {
    screen: Entity<Screen>,
    panels: Entity<Panels>,
    peer: Option<Entity<Screen>>,
}

pub struct Hub {
    pub me: Me,
    pub phones: Vec<Phone>,
    /// the hub doesn't answer: why
    lost: Option<String>,
    page: Option<Page>,
    /// the device to open once the list is there
    want: Option<String>,
    /// devices in a window of their own
    own: HashMap<String, AnyWindowHandle>,
    /// a phone's window shows the panels in place of the screen
    side: bool,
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
    fn new(want: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Hub {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok((me, list, hub)) = this.update(cx, |_, cx| (net::request("/api/me".into(), None, cx), net::request("/api/phones".into(), None, cx), net::request("/api/hub/state".into(), None, cx))) else { return };
                let (me, list, hub) = (me.await, list.await, hub.await);
                let _ = this.update_in(cx, |h: &mut Hub, window, cx| h.dress(hub.ok(), window, cx));
                if this.update_in(cx, |h: &mut Hub, window, cx| h.read(me, list, window, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
        })
        .detach();
        Hub { me: Me::default(), phones: vec![], lost: None, page: None, want, own: HashMap::new(), side: false }
    }

    /// Light or dark, as the hub's settings say (or as the system is)
    fn dress(&mut self, hub: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let mode = match hub.as_ref().and_then(|h| h["hub"]["appearance"].as_str()) {
            Some("dark") => component::ThemeMode::Dark,
            Some("light") => component::ThemeMode::Light,
            _ => window.appearance().into(),
        };
        if cx.theme().mode != mode {
            component::Theme::change(mode, Some(window), cx);
            #[cfg(target_family = "wasm")]
            component::Theme::update(cx, |t| t.font_family = "Inter Variable".into());
        }
    }

    fn read(&mut self, me: Result<Value, String>, list: Result<Value, String>, window: &mut Window, cx: &mut Context<Self>) {
        match (me, list) {
            (Ok(me), Ok(list)) => {
                self.me = serde_json::from_value(me).unwrap_or_default();
                self.phones = serde_json::from_value::<PhoneList>(list).unwrap_or_default().phones;
                self.lost = None;
            }
            (Err(e), _) | (_, Err(e)) => self.lost = Some(e),
        }
        if let Some(w) = self.want.take_if(|_| !self.phones.is_empty())
            && let Some(id) = self.phones.iter().find(|p| p.id == w || p.name == w).map(|p| p.id.clone())
        {
            self.open(id, window, cx);
        }
        self.follow(window, cx);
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
        let s = self.screen(id.clone(), false, window, cx);
        // (its buttons show its state)
        cx.observe(&s, |_, _, cx| cx.notify()).detach();
        let (hub, screen) = (cx.weak_entity(), s.clone());
        let panels = cx.new(|cx| Panels::new(id, hub, screen, window, cx));
        self.page = Some(Page { screen: s, panels, peer: None });
        self.side = false;
        self.follow(window, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.page = None;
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
            let _ = (window, cx);
            host::new_window(&format!("#/float/{}", net::enc(&id)));
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let _ = window;
            let (title, wide) = self.phones.iter().find(|p| p.id == id).map(|p| (p.name.clone(), matches!(p.platform.as_str(), "tvos" | "xros" | "macos"))).unwrap_or_default();
            let (hub, id2) = (cx.entity(), id.clone());
            let options = window_options(if wide { size(px(1100.), px(680.)) } else { size(px(480.), px(880.)) }, cx);
            let opened = cx.open_window(options, move |window, cx| {
                window.set_window_title(&title);
                let own = cx.new(|cx| Own::new(id2, hub, window, cx));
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
        let word = match what { "start" => "Starting", "stop" => "Stopping", "pause" => "Paused", "resume" => "Resumed", "take-over" => "Took over", "hand-back" => "Handed back", _ => "Restarting" };
        self.ask(format!("/api/phones/{}/{what}", net::enc(&p.id)), json!({}), format!("{word} {}", p.name), window, cx);
    }

    fn sidebar(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.page.as_ref().map(|p| p.screen.read(cx).id.clone());
        let t = cx.theme();
        let (dot_on, dot_off, dim, over) = (t.success, t.border, t.muted_foreground, t.accent);
        v_flex().when_else(narrow, |d| d.w_full(), |d| d.w(px(224.)).flex_none()).h_full().bg(t.sidebar).border_r_1().border_color(t.border).p_2().gap_1()
            .child(h_flex().h_8().px_2().font_weight(FontWeight::SEMIBOLD).child("x86Sim"))
            .child(v_flex().id("devices").flex_1().min_h_0().overflow_y_scroll().gap_0p5().children(self.phones.iter().map(|p| {
                let id = p.id.clone();
                h_flex().id(SharedString::from(p.id.clone())).h_10().px_2().gap_2().flex_none().rounded_md().cursor_pointer()
                    .when(open.as_ref() == Some(&p.id), |d| d.bg(over)).hover(|d| d.bg(over))
                    .child(icon(match p.kind() { "tv" => "tv", "watch" => "watch", "vision" => "eye", "ipad" => "tablet", _ => "smartphone" }).small())
                    .child(v_flex().flex_1().min_w_0().child(div().text_sm().truncate().child(p.name.clone())).child(div().text_xs().text_color(dim).truncate().child(format!("{} · {}", p.model, p.os))))
                    .child(div().size_2().flex_none().rounded_full().bg(if p.live() { dot_on } else { dot_off }))
                    .on_click(cx.listener(move |h, _, window, cx| h.open(id.clone(), window, cx)))
            })))
            .children(self.lost.clone().map(|e| div().p_2().text_xs().text_color(cx.theme().danger).child(e)))
    }

    fn header(&self, p: &Phone, narrow: bool, tight: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (running, off) = (p.state == "running", !p.live() && p.state != "stopping");
        let b = |id: &'static str, name: &'static str, label: String, about: String| Button::new(id).small().outline().icon(icon(name)).map(|b| if narrow { b.tooltip(label) } else { b.label(label).when(!about.is_empty(), |b| b.tooltip(about)) });
        let act = |what: &'static str, name: &'static str, label: &str, about: &str, cx: &mut Context<Self>| { let p = p.clone(); b(what, name, label.into(), about.into()).on_click(cx.listener(move |h, _, window, cx| h.power(&p, what, window, cx))) };
        let control = self.me.role == "control";
        let pending = p.pair_pending && self.me.phone.is_none();
        let main = if off && !p.installed {
            let p2 = p.clone();
            let label = match &p.fetch { Some(f) => match (f.phase.as_str(), f.pct) { ("downloading", Some(x)) => format!("Downloading · {}%", x.round()), ("unpacking", _) => "Unpacking…".into(), ("decrypting", _) => "Decrypting…".into(), _ => "Downloading…".into() }, None => format!("Get {}", p.os) };
            b("get", "download", label, "Download its version to this computer".into()).disabled(p.fetch.is_some()).on_click(cx.listener(move |h, _, window, cx| h.fetch(&p2, window, cx)))
        } else if off {
            act("start", "play", "Start", "", cx).primary()
        } else {
            act("stop", "square", "Stop", "Shut this device down; its apps and data are kept", cx).disabled(p.state == "stopping")
        };
        let again = p.needs_restart || pending;
        let p2 = p.clone();
        let restart = b("restart", "refresh-cw", if again { "Restart to apply".into() } else { "Restart".into() }, if pending { "Pairing changed since this device started" } else if again { "Settings changed since this device started" } else { "Stop and start again" }.into())
            .when(again, |b| b.primary())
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
                    .child(if p.taken_over { act("hand-back", "hand", "Hand back", "Let agents act on it again", cx).primary() } else { act("take-over", "hand", "Take over", "Agents can only look at it until you hand it back", cx) })
                    .child(restart)
                    .child(if p.paused { act("resume", "play", "Resume", "Let it run on where it was", cx) } else { act("pause", "pause", "Pause", "Freeze it: no CPU, its memory kept", cx) }))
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
        // a phone's window shows the devices or one of them, its buttons in rows below the screen
        let wide = window.viewport_size().width;
        let narrow = wide < px(760.);
        let phone = self.phone(cx).cloned();
        // no ground of its own: in the browser the device's picture lies under the app (picture.rs)
        h_flex().size_full().items_start().text_color(cx.theme().foreground)
            .when(!narrow || self.page.is_none(), |d| d.child(self.sidebar(narrow, cx)))
            .map(|d| match (&self.page, phone) {
                (Some(page), Some(p)) => {
                    let side = (!narrow && wide >= px(1100.)) || self.side;
                    let panels = side.then(|| div().h_full().when_else(narrow, |d| d.w_full(), |d| d.w(px(352.)).flex_none().border_l_1().border_color(cx.theme().border)).child(page.panels.clone()));
                    let stage = (!narrow || !self.side).then(|| self.stage(page, narrow, false, cx));
                    d.child(v_flex().flex_1().min_w_0().h_full().child(self.header(&p, narrow, wide < px(1100.), cx)).child(h_flex().flex_1().min_h_0().w_full().items_start().children(stage.map(|s| div().flex_1().min_w_0().h_full().child(s))).children(panels)))
                }
                _ if narrow => d,
                _ => d.child(v_flex().flex_1().h_full().items_center().justify_center().bg(cx.theme().muted).text_sm().text_color(cx.theme().muted_foreground).child(if self.phones.is_empty() { "No devices" } else { "Pick a device" })),
            })
    }
}

/// A device in a window of its own: its screen, pair and buttons
struct Own {
    hub: Entity<Hub>,
}

impl Own {
    /// The window has a hub of its own (its own list, its own page), so it lives when the first window closes
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    fn new(id: String, _from: Entity<Hub>, window: &mut Window, cx: &mut Context<Self>) -> Own {
        let hub = cx.new(|cx| Hub::new(Some(id), window, cx));
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        Own { hub }
    }
}

impl Render for Own {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage = self.hub.update(cx, |h, cx| h.page.take().map(|p| { let s = h.stage(&p, false, true, cx); h.page = Some(p); s }));
        div().size_full().text_color(cx.theme().foreground).children(stage)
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

/// `own`: the device alone in its window (the browser's `#/float/`)
pub fn run(app: Application, device: Option<String>, own: bool) {
    app.run(move |cx| {
        gpui_kit::init(cx);
        #[cfg(target_family = "wasm")]
        {
            let _ = cx.text_system().add_fonts([&include_bytes!("../fonts/Inter-Regular.ttf")[..], include_bytes!("../fonts/Inter-Medium.ttf"), include_bytes!("../fonts/Inter-SemiBold.ttf")].map(std::borrow::Cow::Borrowed).to_vec());
            component::Theme::update(cx, |t| t.font_family = "Inter Variable".into());
        }
        cx.open_window(window_options(size(px(1440.), px(900.)), cx), move |window, cx| {
            window.set_window_title("x86Sim");
            let hub = cx.new(|cx| Hub::new(device.clone(), window, cx));
            if own {
                let own = cx.new(|cx| Own::new(device.unwrap_or_default(), hub, window, cx));
                return cx.new(|cx| root(own, window, cx));
            }
            cx.new(|cx| root(hub, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    platform::web_init();
    let at = web_sys::window().and_then(|w| w.location().hash().ok()).unwrap_or_default();
    let (own, device) = (at.strip_prefix("#/float/").map(String::from), at.strip_prefix("#/phone/").map(String::from));
    run(gpui_kit::application().with_assets(assets::Icons), own.clone().or(device), own.is_some());
}
