//! One device's screen: its socket (core share/server.rs `session`), the picture, the mouse, wheel and keys on it
use crate::input::{self, Drag, Keys};
use crate::net::{self, Ev, Socket};
use crate::picture::{Picture, Say};
use futures::{StreamExt, channel::mpsc::UnboundedSender};
use gpui_kit::component::ActiveTheme;
use gpui_kit::{prelude::*, *};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use x86sim_hubapi::Phone;

/// The bezel round the picture
const BEZEL: f32 = 6.0;

pub struct Screen {
    pub id: String,
    pub hello: Value,
    pub state: Value,
    pub size: (u32, u32),
    phone: Option<Phone>,
    socket: Option<Socket>,
    /// the socket's number: what an earlier one still says is dropped
    n: u64,
    raw: bool,
    asked: u32,
    picture: Picture,
    focus: FocusHandle,
    keys: Keys,
    drag: Option<Drag>,
    /// where the picture was last painted
    at: Rc<Cell<Bounds<Pixels>>>,
    scale: Cell<f32>,
    tx: UnboundedSender<(u64, Ev)>,
}

/// Something to tell the person
pub struct Told(pub String);
impl EventEmitter<Told> for Screen {}

impl Screen {
    pub fn new(id: String, cx: &mut Context<Self>) -> Screen {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<(u64, Ev)>();
        let (say, mut said) = futures::channel::mpsc::unbounded::<Say>();
        cx.spawn(async move |this, cx| {
            while let Some((n, mut ev)) = rx.next().await {
                // frames that waited while the window drew: only the newest is worth showing (each stands alone unencoded)
                let mut later = vec![];
                while let (Ev::Packet(_), Ok((m, next))) = (&ev, rx.try_recv()) {
                    if m == n && matches!(next, Ev::Packet(_)) && cfg!(not(target_family = "wasm")) { ev = next } else { later.push((m, next)) }
                }
                if this.update(cx, |s: &mut Screen, cx| { s.take(n, ev, cx); for (m, e) in later { s.take(m, e, cx) } }).is_err() {
                    return;
                }
            }
        }).detach();
        cx.spawn(async move |this, cx| {
            while let Some(s) = said.next().await {
                if this.update(cx, |t: &mut Screen, cx| t.said(s, cx)).is_err() {
                    return;
                }
            }
        }).detach();
        // the stream follows the room the picture has, once that has stopped changing
        cx.spawn(async move |this, cx| {
            let mut last = 0;
            loop {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                let ok = this.update(cx, |s: &mut Screen, cx| {
                    let w = s.want();
                    if w != 0 && (s.socket.is_none() || (w != s.asked && w == last)) {
                        s.connect(w, cx);
                    }
                    last = w;
                });
                if ok.is_err() {
                    return;
                }
            }
        }).detach();
        Screen { id, hello: Value::Null, state: Value::Null, size: (0, 0), phone: None, socket: None, n: 0, raw: true, asked: 0, picture: Picture::new(move |s| { let _ = say.unbounded_send(s); }), focus: cx.focus_handle(), keys: Keys::default(), drag: None, at: Rc::default(), scale: Cell::new(1.0), tx }
    }

    pub fn set_phone(&mut self, p: &Phone, cx: &mut Context<Self>) {
        if self.phone.as_ref() != Some(p) {
            self.phone = Some(p.clone());
            cx.notify();
        }
    }

    pub fn running(&self) -> bool {
        self.state["running"] == true
    }

    pub fn platform(&self) -> String {
        self.hello["platform"].as_str().map(String::from).or(self.phone.as_ref().map(|p| p.platform.clone())).unwrap_or_default()
    }

    pub fn send(&self, v: Value) {
        if let Some(s) = &self.socket {
            s.send(&v);
        }
    }

    /// The stream's width for the room there is: the picture's own pixels, in steps of 16
    fn want(&self) -> u32 {
        (f32::from(self.at.get().size.width) * self.scale.get()).max(0.0) as u32 / 16 * 16
    }

    fn connect(&mut self, w: u32, _: &mut Context<Self>) {
        self.n += 1;
        self.asked = w;
        self.picture.reset();
        let tx = (self.n, self.tx.clone());
        self.socket = Socket::open(&format!("/ws/{}?codec=h264&w={}&q=1&fps=0{}", net::enc(&self.id), w.max(240), if self.raw { "&raw=1" } else { "" }), tx);
    }

    fn take(&mut self, n: u64, ev: Ev, cx: &mut Context<Self>) {
        if n != self.n {
            return;
        }
        match ev {
            Ev::Packet(p) => {
                self.picture.packet(p, cx);
                #[cfg(not(target_family = "wasm"))]
                cx.notify();
            }
            Ev::Closed => {
                self.socket = None;
                self.state = Value::Null;
                cx.notify();
            }
            Ev::Text(v) => {
                match v["t"].as_str().unwrap_or("") {
                    "hello" => self.hello = v,
                    "state" => {
                        let was = self.running();
                        self.state = v;
                        if self.running() && !was {
                            self.send(json!({"t": "key-frame"}));
                        }
                    }
                    "slow" => self.said(Say::Slow, cx),
                    "error" => cx.emit(Told(v["error"].as_str().unwrap_or("").into())),
                    _ => return,
                }
                cx.notify();
            }
        }
    }

    fn said(&mut self, s: Say, cx: &mut Context<Self>) {
        match s {
            Say::Size(w, h) => {
                self.size = (w, h);
                cx.notify();
            }
            Say::Send(v) => self.send(v),
            Say::Slow => {
                self.raw = false;
                self.connect(self.asked, cx);
            }
        }
    }

    /// Where the picture goes in `room`: the device's shape, as large as fits
    fn fit(&self, room: Bounds<Pixels>) -> Bounds<Pixels> {
        let own = self.phone.as_ref().filter(|p| p.screen.len() == 2 && p.screen[0] > 0.0).map(|p| (p.screen[0] as f32, p.screen[1] as f32)).unwrap_or((390.0, 844.0));
        let (w, h) = match self.size {
            (0, _) | (_, 0) => own,
            // the picture's turn, the device's exact shape
            (w, h) if (w > h) != (own.0 > own.1) => (own.1, own.0),
            (w, h) if ((w as f32 / h as f32) / (own.0 / own.1) - 1.0).abs() < 0.02 => own,
            (w, h) => (w as f32, h as f32),
        };
        let m = 2.0 * (BEZEL + 18.0);
        let k = ((f32::from(room.size.width) - m) / w).min((f32::from(room.size.height) - m) / h).max(0.02);
        let s = size(px(w * k), px(h * k));
        Bounds::new(point(room.origin.x + (room.size.width - s.width) / 2., room.origin.y + (room.size.height - s.height) / 2.), s)
    }

    /// A place in the window as a part of the picture (0..1), and whether it is on it
    fn norm(&self, p: Point<Pixels>) -> ((f32, f32), bool) {
        let b = self.at.get();
        if b.size.width <= px(0.) {
            return ((0.0, 0.0), false);
        }
        ((((p.x - b.origin.x) / b.size.width).clamp(0.0, 1.0), ((p.y - b.origin.y) / b.size.height).clamp(0.0, 1.0)), b.contains(&p))
    }

    fn mouse(&self) -> bool {
        self.hello["mouse"] == true
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (p, on) = self.norm(e.position);
        if !on || !self.running() {
            return;
        }
        window.focus(&self.focus, cx);
        if self.mouse() {
            let b = match e.button { MouseButton::Left => 1, MouseButton::Right => 2, _ => 4 };
            self.send(json!({"t": "pointer", "a": "at", "x": p.0, "y": p.1, "b": b}));
            return;
        }
        if e.button != MouseButton::Left {
            return;
        }
        let d = match self.platform().as_str() {
            "tvos" => Drag::Select,
            "xros" => Drag::Gaze,
            _ if e.modifiers.alt => Drag::Pinch(p),
            _ if e.modifiers.shift => Drag::Pan,
            _ => Drag::One,
        };
        self.drag = Some(d);
        d.say("down", p).into_iter().for_each(|v| self.send(v));
    }

    fn moved(&mut self, e: &MouseMoveEvent) {
        let (p, on) = self.norm(e.position);
        if self.mouse() && self.running() {
            let b = match e.pressed_button { Some(MouseButton::Left) => 1, Some(MouseButton::Right) => 2, Some(_) => 4, None => 0 };
            if on || b != 0 {
                self.send(json!({"t": "pointer", "a": "at", "x": p.0, "y": p.1, "b": b}));
            }
        } else if let Some(d) = self.drag {
            d.say("move", p).into_iter().for_each(|v| self.send(v));
        } else if on && self.running() && self.platform() == "xros" {
            self.send(json!({"t": "pointer", "a": "at", "x": p.0, "y": p.1}));
        }
    }

    fn up(&mut self, e: &MouseUpEvent) {
        let (p, on) = self.norm(e.position);
        if let Some(d) = self.drag.take() {
            d.say("up", p).into_iter().for_each(|v| self.send(v));
        } else if self.mouse() && on {
            self.send(json!({"t": "pointer", "a": "at", "x": p.0, "y": p.1, "b": 0}));
        }
    }

    fn wheel(&mut self, e: &ScrollEvent) {
        let (p, on) = self.norm(e.position);
        if !on || !self.running() || matches!(self.drag, Some(Drag::One | Drag::Pinch(_) | Drag::Pan)) {
            return;
        }
        // GPUI's deltas move the content; the hub takes the browser's, which move the view
        let (m, dx, dy) = match e.delta {
            ScrollDelta::Pixels(d) => (0, -f32::from(d.x), -f32::from(d.y)),
            ScrollDelta::Lines(d) => (1, -d.x / 3.0, -d.y / 3.0),
        };
        let b = self.at.get().size;
        self.send(json!({"t": "wheel", "m": m, "dx": dx, "dy": dy, "x": p.0, "y": p.1, "w": f32::from(b.width), "h": f32::from(b.height)}));
    }

    fn key(&mut self, k: &Keystroke, down: bool, cx: &mut Context<Self>) {
        if !self.running() || (k.key == "tab" && down) {
            return;
        }
        cx.stop_propagation();
        if down && (k.modifiers.control || k.modifiers.platform) && k.key == "v" && !k.modifiers.shift {
            if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.keys.release().into_iter().for_each(|v| self.send(v));
                self.send(json!({"t": "text", "s": t}));
            }
            return;
        }
        if let Some(b) = input::button(&k.key, self.platform() == "tvos") {
            self.send(json!({"t": "button", "n": b, "d": down}));
            return;
        }
        for v in self.keys.sync(&k.modifiers) {
            self.send(v);
        }
        if let Some(v) = input::usage(&k.key).and_then(|u| self.keys.set(u, down)) {
            self.send(v);
        }
    }

    /// What lies over the picture while there is nothing to see
    fn word(&self) -> Option<&'static str> {
        let state = self.phone.as_ref().map(|p| p.state.as_str()).unwrap_or("");
        match (self.running(), state) {
            (true, _) if self.size.0 > 0 => None,
            (_, "starting" | "running") => Some("Starting"),
            (_, "stopping") => Some("Stopping"),
            (_, "off" | "failed") => Some("Off"),
            _ => Some("Connecting"),
        }
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale.set(window.scale_factor());
        let (this, ground, live) = (cx.entity(), cx.theme().muted, self.running());
        let corner = self.hello["corner"].as_f64().or(self.phone.as_ref().and_then(|p| p.corner)).unwrap_or(0.0) as f32;
        let long = matches!(self.platform().as_str(), "tvos" | "xros");
        let word = self.word();
        div()
            .id("screen")
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, cx.listener(|s, e, w, cx| s.down(e, w, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|s, e, w, cx| s.down(e, w, cx)))
            .on_mouse_move(cx.listener(|s, e, _, _| s.moved(e)))
            .on_mouse_up(MouseButton::Left, cx.listener(|s, e, _, _| s.up(e)))
            .on_mouse_up(MouseButton::Right, cx.listener(|s, e, _, _| s.up(e)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|s, e, _, _| s.up(e)))
            .on_scroll(cx.listener(|s, e, _, _| s.wheel(e)))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| if !e.is_held { s.key(&e.keystroke, true, cx) } else { cx.stop_propagation() }))
            .on_key_up(cx.listener(|s, e: &KeyUpEvent, _, cx| s.key(&e.keystroke, false, cx)))
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, _| if s.running() { for v in s.keys.sync(&e.modifiers) { s.send(v) } }))
            .child(
                canvas(|_, _, _| (), move |room, _, window, cx| {
                    let s = this.read(cx);
                    let at = s.fit(room);
                    s.at.set(at);
                    let side = if long { at.size.width.max(at.size.height) } else { at.size.width.min(at.size.height) };
                    let r = (side * corner).max(px(2.));
                    s.picture.ground(room, ground, window);
                    s.picture.paint(at, r, live, window);
                    let b = px(BEZEL);
                    window.paint_quad(quad(at.dilate(b), Corners::all(r + b), transparent_black(), Edges::all(b), rgb(0x18181b), BorderStyle::Solid));
                })
                .size_full(),
            )
            .when_some(word, |d, w| d.child(div().absolute().inset_0().flex().items_center().justify_center().child(div().px_3().py_1().rounded_md().bg(cx.theme().background).text_sm().child(w))))
    }
}
