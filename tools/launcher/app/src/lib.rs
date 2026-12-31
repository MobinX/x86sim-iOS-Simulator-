//! x86Sim's app, one source for the desktop and the browser: the devices, a device's screen with its buttons, the hub's
//! pages. It talks to the hub (`x86sim serve`) in both; net.rs and picture.rs hold what differs.
pub mod assets;
mod device;
mod input;
pub mod net;
mod picture;
mod screen;

use assets::icon;
use gpui_kit::component::{ActiveTheme, Sizable, WindowExt, button::{Button, ButtonVariants}, h_flex, notification::Notification, v_flex};
use gpui_kit::{prelude::*, *};
use screen::{Screen, Told};
use serde_json::{Value, json};
use std::time::Duration;
use x86sim_hubapi::{Me, Phone, PhoneList};

pub struct Hub {
    pub me: Me,
    pub phones: Vec<Phone>,
    /// the hub doesn't answer: why
    pub lost: Option<String>,
    screen: Option<Entity<Screen>>,
    want: Option<String>,
}

impl Hub {
    fn new(want: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Hub {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok((me, list)) = this.update(cx, |_, cx| (net::request("/api/me".into(), None, cx), net::request("/api/phones".into(), None, cx))) else { return };
                let (me, list) = (me.await, list.await);
                if this.update_in(cx, |h: &mut Hub, window, cx| h.read(me, list, window, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
        })
        .detach();
        Hub { me: Me::default(), phones: vec![], lost: None, screen: None, want }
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
        if let Some(w) = self.want.take_if(|_| !self.phones.is_empty()) {
            if let Some(id) = self.phones.iter().find(|p| p.id == w || p.name == w).map(|p| p.id.clone()) {
                self.open(id, window, cx);
            }
        }
        if let Some(s) = self.screen.clone() {
            s.update(cx, |s, cx| {
                if let Some(p) = self.phones.iter().find(|p| p.id == s.id) {
                    s.set_phone(p, cx);
                }
            });
        }
        cx.notify();
    }

    pub fn open(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen.as_ref().is_some_and(|s| s.read(cx).id == id) {
            return;
        }
        let s = cx.new(|cx| Screen::new(id.clone(), cx));
        cx.subscribe_in(&s, window, |_, _, t: &Told, window, cx| window.push_notification(Notification::error(t.0.clone()), cx)).detach();
        cx.observe(&s, |_, _, cx| cx.notify()).detach();
        if let Some(p) = self.phones.iter().find(|p| p.id == id).cloned() {
            s.update(cx, |s, cx| s.set_phone(&p, cx));
        }
        self.screen = Some(s);
        cx.notify();
    }

    pub fn phone(&self, cx: &App) -> Option<&Phone> {
        let id = &self.screen.as_ref()?.read(cx).id;
        self.phones.iter().find(|p| p.id == *id)
    }

    /// Start, stop, restart, pause ... a device; a failure is told
    pub fn power(&mut self, id: &str, what: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let t = net::request(format!("/api/phones/{}/{what}", net::enc(id)), Some(json!({})), cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Err(e) = t.await {
                let _ = this.update_in(cx, |_, window, cx| window.push_notification(Notification::error(e), cx));
            }
        })
        .detach();
    }

    fn sidebar(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.screen.as_ref().map(|s| s.read(cx).id.clone());
        let t = cx.theme();
        let (dot_on, dot_off, muted) = (t.success, t.border, t.muted_foreground);
        v_flex().when_else(narrow, |d| d.w_full(), |d| d.w(px(224.)).flex_none()).h_full().bg(t.sidebar).border_r_1().border_color(t.border).p_2().gap_1()
            .child(h_flex().h_8().px_2().font_weight(FontWeight::SEMIBOLD).child("x86Sim"))
            .child(v_flex().id("devices").flex_1().min_h_0().overflow_y_scroll().gap_0p5().children(self.phones.iter().map(|p| {
                let id = p.id.clone();
                let on = open.as_ref() == Some(&p.id);
                h_flex().id(SharedString::from(p.id.clone())).h_10().px_2().gap_2().rounded_md().cursor_pointer()
                    .when(on, |d| d.bg(cx.theme().accent))
                    .hover(|d| d.bg(cx.theme().accent))
                    .child(icon(match p.kind() { "tv" => "tv", "watch" => "watch", "vision" => "eye", "ipad" => "tablet", _ => "smartphone" }).small())
                    .child(v_flex().flex_1().min_w_0().child(div().text_sm().truncate().child(p.name.clone())).child(div().text_xs().text_color(muted).truncate().child(format!("{} · {}", p.model, p.os))))
                    .child(div().size_2().flex_none().rounded_full().bg(if p.live() { dot_on } else { dot_off }))
                    .on_click(cx.listener(move |h, _, window, cx| h.open(id.clone(), window, cx)))
            })))
            .children(self.lost.clone().map(|e| div().p_2().text_xs().text_color(cx.theme().danger).child(e)))
    }

    fn header(&self, narrow: bool, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = self.phone(cx)?.clone();
        let (running, idle) = (p.state == "running", p.state == "stopping");
        let act = |what: &'static str, label: &'static str, name: &'static str| {
            let id = p.id.clone();
            Button::new(what).small().outline().icon(icon(name)).map(|b| if narrow { b.tooltip(label) } else { b.label(label) }).on_click(cx.listener(move |h, _, window, cx| h.power(&id, what, window, cx)))
        };
        Some(h_flex().h_12().flex_none().px_4().gap_2().bg(cx.theme().background).border_b_1().border_color(cx.theme().border)
            .when(narrow, |d| d.px_2().child(Button::new("back").small().ghost().icon(icon("chevron-left")).tooltip("Devices").on_click(cx.listener(|h, _, _, cx| { h.screen = None; cx.notify(); }))))
            .child(div().text_sm().truncate().font_weight(FontWeight::SEMIBOLD).child(p.name.clone()))
            .when(!narrow, |d| d.child(div().text_xs().text_color(cx.theme().muted_foreground).truncate().child(format!("{} · {} · {}", p.model, p.os, p.shown_state()))))
            .child(div().flex_1())
            .when(self.me.role == "control", |d| {
                d.when(running, |d| d.child(act("restart", "Restart", "refresh-cw")).child(if p.paused { act("resume", "Resume", "play") } else { act("pause", "Pause", "pause") }))
                    .child(if p.live() || idle { act("stop", "Stop", "square") } else { act("start", "Start", "play").primary() })
            }))
    }
}

impl Render for Hub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // a phone's window shows the devices or one of them, its buttons in a row below the screen
        let narrow = window.viewport_size().width < px(760.);
        let control = self.me.role == "control";
        // no ground of its own: in the browser the device's picture lies under the app (picture.rs)
        h_flex().size_full().items_start().text_color(cx.theme().foreground)
            .when(!narrow || self.screen.is_none(), |d| d.child(self.sidebar(narrow, cx)))
            .map(|d| match self.screen.clone() {
                Some(s) => d.child(v_flex().flex_1().min_w_0().h_full().children(self.header(narrow, cx))
                    .child(div().flex_1().min_h_0().w_full().relative().child(s.clone()).when(!narrow, |d| d.children(device::tools(&s, control, false, cx))))
                    .when(narrow, |d| d.children(device::tools(&s, control, true, cx)))),
                None if narrow => d,
                None => d.child(v_flex().flex_1().h_full().items_center().justify_center().bg(cx.theme().muted).text_sm().text_color(cx.theme().muted_foreground).child(if self.phones.is_empty() { "No devices" } else { "Pick a device" })),
            })
    }
}

pub fn run(app: Application, device: Option<String>) {
    app.run(move |cx| {
        gpui_kit::init(cx);
        #[cfg(target_family = "wasm")]
        {
            let _ = cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!("../fonts/Inter-Regular.ttf"))]);
            component::Theme::update(cx, |t| t.font_family = "Inter Variable".into());
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1360.), px(880.)), cx)),
            window_background: if cfg!(target_family = "wasm") { WindowBackgroundAppearance::Transparent } else { WindowBackgroundAppearance::Opaque },
            app_id: Some("x86sim".into()),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            window.set_window_title("x86Sim");
            let hub = cx.new(|cx| Hub::new(device, window, cx));
            cx.new(|cx| {
                let root = base::Root::new(hub, window, cx);
                if cfg!(target_family = "wasm") { root.bg(transparent_black()) } else { root }
            })
        })
        .detach_and_log_err(cx);
    });
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    platform::web_init();
    let device = web_sys::window().and_then(|w| w.location().hash().ok()).and_then(|h| h.strip_prefix("#/phone/").map(String::from));
    run(gpui_kit::application().with_assets(assets::Icons), device);
}
