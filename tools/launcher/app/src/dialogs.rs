//! What is asked before a device is renamed, copied, erased or removed
use crate::{Hub, net, ui::*};
use gpui_kit::component::{Sizable, WindowExt, button::{Button, ButtonVariant, ButtonVariants}, dialog::{DialogAction, DialogClose, DialogFooter}, input::{Input, InputState}};
use gpui_kit::{prelude::*, *};
use serde_json::json;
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

/// Cancel, and what the dialog does
pub fn buttons(ok: &'static str) -> DialogFooter {
    DialogFooter::new().gap_2().child(DialogClose::new().child(Button::new("cancel").small().outline().label("Cancel"))).child(DialogAction::new().child(Button::new("ok").small().primary().label(ok)))
}
