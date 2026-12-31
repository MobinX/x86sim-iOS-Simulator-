//! What is asked before a device is renamed, copied, erased or removed
use crate::{Hub, net, ui::*};
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, WindowExt, button::{Button, ButtonVariant, ButtonVariants}, h_flex, v_flex, dialog::{DialogAction, DialogClose, DialogFooter}, input::{Input, InputState}};
use gpui_kit::{prelude::*, *};
use serde_json::{Value, json};
use std::sync::Arc;
use x86sim_hubapi::Phone;

fn path(p: &Phone, what: &str) -> String {
    format!("/api/phones/{}/{what}", net::enc(&p.id))
}

/// Asks for a name and posts it
fn name(p: Phone, hub: Entity<Hub>, title: String, label: &'static str, was: String, ok: &'static str, what: &'static str, window: &mut Window, cx: &mut App) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(was));
    window.open_dialog(cx, move |d, _, _| {
        let (i, h, p) = (input.clone(), hub.clone(), p.clone());
        d.title(title.clone()).child(field(label, "", Input::new(&input))).footer(buttons(ok)).on_ok(move |_, window, cx| {
            let n = i.read(cx).value().trim().to_string();
            if n.is_empty() || (what == "rename" && n == p.name) {
                return false;
            }
            h.update(cx, |h, cx| h.ask(path(&p, what), json!({"name": n}), if what == "rename" { format!("Renamed to {n}") } else { "Cloned".into() }, window, cx));
            true
        })
    });
}

pub fn rename(p: Phone, hub: Entity<Hub>, window: &mut Window, cx: &mut App) {
    let (title, was) = (format!("Rename {}", p.name), p.name.clone());
    name(p, hub, title, "Name", was, "Rename", "rename", window, cx);
}

pub fn clone(p: Phone, hub: Entity<Hub>, window: &mut Window, cx: &mut App) {
    let (title, was) = (format!("Clone {}", p.name), format!("{} copy", p.name));
    name(p, hub, title, "Name of the copy", was, "Clone", "clone", window, cx);
}

fn sure(p: Phone, hub: Entity<Hub>, title: String, about: String, ok: &'static str, what: &'static str, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |a, _, _| {
        let (h, p) = (hub.clone(), p.clone());
        a.title(title.clone()).description(about.clone()).confirm().ok_text(ok).ok_variant(ButtonVariant::Danger).on_ok(move |_, window, cx| {
            h.update(cx, |h, cx| {
                h.ask(path(&p, what), json!({}), if what == "erase" { "Erased" } else { "Removed" }, window, cx);
                if what == "remove" {
                    h.close(cx);
                }
            });
            true
        })
    });
}

pub fn erase(p: Phone, hub: Entity<Hub>, window: &mut Window, cx: &mut App) {
    let (title, about) = (format!("Erase all content and settings of {}?", p.name), format!("{} · {}", p.model, p.os));
    sure(p, hub, title, about, "Erase", "erase", window, cx);
}

/// (what goes and how large it is comes from the hub first)
pub fn remove(p: Phone, hub: Entity<Hub>, window: &mut Window, cx: &mut App) {
    let t = net::request(path(&p, "remove"), None, cx);
    window.spawn(cx, async move |cx| {
        let r = t.await;
        let _ = cx.update(|window, cx| match r {
            Ok(v) if v["default"] == true => failed("The main device stays", window, cx),
            Ok(v) if v["running"] == true => failed("Stop it first", window, cx),
            Ok(v) => {
                let b = num(&v["bytes"]);
                let (title, about) = (format!("Remove {}?", p.name), format!("Apps, data and settings · {}", if b < 1e6 { "under 1 MB".into() } else { mem(b / 1048576.0) }));
                sure(p, hub, title, about, "Remove", "remove", window, cx)
            }
            Err(e) => failed(e, window, cx),
        });
    })
    .detach();
}

/// A new link to a device: what it may do, how long; its addresses once it is made
struct Share {
    id: String,
    role: String,
    ttl: String,
    made: Option<Value>,
    qr: Option<Arc<Image>>,
    making: bool,
}

pub fn share(id: String, name: String, window: &mut Window, cx: &mut App) {
    let s = cx.new(|_| Share { id, role: "view".into(), ttl: "3600".into(), made: None, qr: None, making: false });
    window.open_dialog(cx, move |d, _, _| d.title(format!("Share {name}")).w(px(520.)).child(s.clone()));
}

impl Share {
    fn make(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.making = true;
        let t = net::request("/api/links".into(), Some(json!({"phone": self.id, "role": self.role, "ttl_s": self.ttl.parse::<u64>().unwrap_or(3600)})), cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = t.await;
            // the code is of the address others reach
            let best = r.as_ref().ok().and_then(|m| { let u = all(&m["urls"]); u.iter().find(|x| x["kind"] != "local").or(u.first()).map(|x| text(&x["url"])) }).unwrap_or_default();
            let qr = this.update(cx, |_, cx| net::file(format!("/api/qr.svg?text={}", net::enc(&best)), cx));
            let qr = if let Ok(q) = qr { q.await.ok() } else { None };
            let _ = this.update_in(cx, |s, window, cx| {
                s.making = false;
                match r { Ok(m) => (s.made, s.qr) = (Some(m), qr.map(|b| Arc::new(Image::from_bytes(ImageFormat::Svg, b)))), Err(e) => failed(e, window, cx) }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Share {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (a, b) = (cx.entity(), cx.entity());
        let ttls = [("900", "15 min"), ("3600", "1 hour"), ("28800", "8 hours"), ("86400", "1 day"), ("604800", "1 week")].map(|(v, l)| (v.to_string(), l.to_string())).to_vec();
        v_flex().gap_4()
            .child(field("Access", "", seg("share-role", &[("view", "Watch only"), ("control", "Watch and drive")], &self.role, false, move |v, _, cx| { let v = v.to_string(); a.update(cx, |s, cx| { (s.role, s.made) = (v, None); cx.notify() }) })))
            .child(h_flex().items_end().justify_between().child(field("Expires", "", pick("share-ttl", ttls, &self.ttl, "", false, move |v, _, cx| { let v = v.to_string(); b.update(cx, |s, cx| { (s.ttl, s.made) = (v, None); cx.notify() }) })))
                .child(Button::new("share-make").primary().small().label(if self.making { "Making…" } else { "Make link" }).disabled(self.making).on_click(cx.listener(|s, _, window, cx| s.make(window, cx)))))
            .children(self.made.as_ref().map(|m| {
                let urls = all(&m["urls"]);
                h_flex().items_start().gap_3().p_3().rounded_md().border_1().border_color(cx.theme().border)
                    .children(self.qr.clone().map(|q| div().flex_none().p_1p5().rounded_md().bg(white()).child(img(q).size(px(104.)))))
                    .child(v_flex().flex_1().min_w_0().gap_2().children(urls.iter().map(|u| {
                        let (url, kind) = (text(&u["url"]), match u["kind"].as_str().unwrap_or("") { "local" => "Here", "lan" => "Network", "tailscale" => "Tailscale", "funnel" => "Funnel", "cloudflared" => "Cloudflare", o => o }.to_string());
                        let c = url.clone();
                        h_flex().gap_2().text_xs().child(badge("", kind)).child(div().flex_1().min_w_0().truncate().child(url.clone())).child(act(format!("copy {url}"), "Copy", "").on_click(move |_, window, cx| copy(c.clone(), window, cx)))
                    })).when(urls.iter().all(|u| u["kind"] == "local"), |d| d.child(muted("This machine only", cx))))
            }))
    }
}

/// Cancel, and what the dialog does
pub fn buttons(ok: &'static str) -> DialogFooter {
    DialogFooter::new().gap_2().child(DialogClose::new().child(Button::new("cancel").small().outline().label("Cancel"))).child(DialogAction::new().child(Button::new("ok").small().primary().label(ok)))
}
