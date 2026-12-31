//! The tools beside a device's screen: its hardware buttons (held as long as they are pressed) and gestures, then the
//! viewer's own (sound, video, screenshot), then the rare ones
use crate::screen::Screen;
use crate::{Hub, host, net, ui::*};
use gpui_kit::component::{ActiveTheme, Disableable, Selectable, WindowExt, button::Button, h_flex, input::{Textarea, TextareaState}, menu::{DropdownMenu, PopupMenuItem}, v_flex};
use gpui_kit::{prelude::*, *};
use serde_json::{Value, json};
use x86sim_hubapi::Phone;

/// A device's buttons: name, icon, what it says, its message (None: a hardware button, held)
type Tool = (&'static str, &'static str, &'static str, Option<Value>);

fn buttons(platform: &str, rotates: bool) -> Vec<Tool> {
    let hw = |n, i, l| (n, i, l, None);
    let mut v = match platform {
        "tvos" => vec![hw("tv", "tv", "TV / home"), hw("volup", "volume-2", "Volume up"), hw("voldown", "volume-1", "Volume down"), hw("mute", "bell-off", "Mute"), hw("menu", "arrow-left", "Back (Esc)"), hw("playpause", "play", "Play / Pause")],
        "watchos" | "xros" => vec![
            hw("home", "circle-dot", "Digital Crown: press"),
            ("crown-up", "chevron-up", "Digital Crown: turn up", Some(json!({"t": "crown", "d": -120}))),
            ("crown-down", "chevron-down", "Digital Crown: turn down", Some(json!({"t": "crown", "d": 120}))),
            hw("side", "lock", if platform == "xros" { "Top button" } else { "Side button" }),
        ],
        "ios" => vec![hw("home", "house", "Home"), hw("lock", "lock", "Lock: the side button"), hw("volup", "volume-2", "Volume up"), hw("voldown", "volume-1", "Volume down"), ("app-switcher", "layers", "App Switcher", Some(json!({"t": "sys", "a": "app_switcher"})))],
        // a Mac has its keyboard and mouse, HomeView its screen
        _ => vec![],
    };
    if platform == "ios" && rotates {
        v.push(("rotate-left", "rotate-ccw", "Rotate left", Some(json!({"t": "rotate", "dir": "left"}))));
        v.push(("rotate-right", "rotate-cw", "Rotate right", Some(json!({"t": "rotate", "dir": "right"}))));
    }
    if platform == "watchos" {
        v.push(("double-tap", "hand", "Double tap (hand gesture)", Some(json!({"t": "sys", "a": "double_tap"}))));
        v.push(("wrist-flick", "waves-horizontal", "Wrist flick (hand gesture)", Some(json!({"t": "sys", "a": "wrist_flick"}))));
    }
    v
}

fn button((name, i, label, say): Tool, screen: &Entity<Screen>, off: bool, cx: &App) -> AnyElement {
    let (s, id) = (screen.clone(), format!("{} {name}", screen.entity_id()));
    match say {
        Some(v) => tool(id, i, label).disabled(off).on_click(move |_, _, cx| s.read(cx).send(v.clone())).into_any_element(),
        None => hold(id, i, label, off, cx, move |down, cx| s.update(cx, |s, _| s.press(name, down))).into_any_element(),
    }
}

/// The paired device's few buttons
pub fn pair_buttons(p: &Phone, screen: &Entity<Screen>, cx: &App) -> Vec<AnyElement> {
    let few: &[&str] = if p.platform == "watchos" { &["home", "crown-up", "crown-down", "side"] } else { &["home", "lock"] };
    buttons(&p.platform, false).into_iter().filter(|b| few.contains(&b.0)).map(|b| button(b, screen, p.state != "running", cx)).collect()
}

/// Types text into the device: what its keyboard here can't
fn type_dialog(screen: &Entity<Screen>, window: &mut Window, cx: &mut App) {
    let (s, t) = (screen.clone(), cx.new(|cx| TextareaState::new(window, cx).placeholder("US keyboard characters")));
    window.open_dialog(cx, move |d, _, _| {
        let (s, t2) = (s.clone(), t.clone());
        d.title("Type into the device").child(Textarea::new(&t).h(px(120.))).footer(crate::dialogs::buttons("Type it")).on_ok(move |_, _, cx| {
            let text = t2.read(cx).value().to_string();
            s.update(cx, |s, _| s.type_text(&text));
            true
        })
    });
}

/// `row`: under the screen, on a phone; else a column beside it. `own`: in a window of its own
pub fn tools(screen: &Entity<Screen>, phone: Option<&Phone>, control: bool, row: bool, own: bool, cx: &mut Context<Hub>) -> impl IntoElement + use<> {
    let s = screen.read(cx);
    let (platform, off, sound, rec, tab, pointer) = (s.platform(), !s.running(), s.sound_on, s.recording(), s.send_tab, s.pointer);
    let rotates = phone.is_some_and(|p| p.caps.iter().any(|c| c == "simulate"));
    let ipad = phone.is_some_and(|p| p.ipad);
    let ios = platform == "ios";
    let (line, ground) = (cx.theme().border, cx.theme().background);
    let pill = || if row { h_flex().flex_wrap().justify_center().gap_0p5() } else { v_flex().p_1().gap_0p5().rounded_lg().border_1().border_color(line).bg(ground) };
    let on = |f: fn(&mut Screen, &mut Window, &mut Context<Screen>)| { let s = screen.clone(); move |_: &ClickEvent, window: &mut Window, cx: &mut App| s.update(cx, |s, cx| f(s, window, cx)) };
    let mut device: Vec<AnyElement> = vec![];
    if control {
        device.extend(buttons(&platform, rotates).into_iter().map(|b| button(b, screen, off, cx)));
        if ios && ipad {
            device.push(tool("pointer", "mouse-pointer-2", "The mouse drives the iPad's pointer").disabled(off).selected(pointer).on_click(on(|s, _, cx| { let b = !s.pointer; s.set_pointer(b, cx) })).into_any_element());
        }
        let s = screen.clone();
        device.push(tool("type", "keyboard", "Type text into the device").disabled(off).on_click(move |_, window, cx| type_dialog(&s, window, cx)).into_any_element());
    }
    let id = s.id.clone();
    let shot = |marks: bool| {
        let (path, name) = (format!("/api/phones/{}/screenshot.png{}", net::enc(&id), if marks { "?marks=all" } else { "" }), phone.map(|p| p.name.clone()).unwrap_or_default());
        move |window: &mut Window, cx: &mut App| {
            let t = host::save_url(path.clone(), host::file_name("screenshot", &name, "png"), cx);
            crate::tell_app(t, window, cx)
        }
    };
    let (plain, marked) = (shot(false), shot(true));
    let mut mine: Vec<AnyElement> = vec![];
    if !row && !own {
        let id = id.clone();
        mine.push(tool("detach", "picture-in-picture-2", "The screen and its buttons in a window of their own").on_click(cx.listener(move |h, _, window, cx| h.detach(id.clone(), window, cx))).into_any_element());
    } else if own {
        mine.push(tool("attach", "picture-in-picture", "Back into the first window").on_click(cx.listener(|h, _, window, cx| h.attach(window, cx))).into_any_element());
    }
    if control {
        mine.push(tool("tab", "arrow-right-to-line", "Tab goes to the device until the screen loses the focus · F6 leaves it").disabled(off).selected(tab).on_click(on(Screen::set_send_tab)).into_any_element());
    }
    mine.push(tool("sound", if sound { "headphones" } else { "headphone-off" }, "The device's sound here").selected(sound).on_click(on(Screen::toggle_sound)).into_any_element());
    mine.push(tool("record", if rec { "square" } else { "video" }, "Record the screen to a video file").selected(rec).on_click(on(Screen::toggle_recording)).into_any_element());
    mine.push(tool("shot", "camera", "Screenshot (PNG)").on_click(move |_, window, cx| plain(window, cx)).into_any_element());
    let (s2, siri, marked) = (screen.clone(), control && matches!(platform.as_str(), "ios" | "tvos"), std::rc::Rc::new(marked));
    let more: Button = tool("more", "ellipsis", "More tools");
    mine.push(more.dropdown_menu(move |menu, _, _| {
        let press = |n: &'static str| { let s = s2.clone(); move |_: &ClickEvent, _: &mut Window, cx: &mut App| for d in [true, false] { s.read(cx).send(json!({"t": "button", "n": n, "d": d})) } };
        let (s3, marked) = (s2.clone(), marked.clone());
        let mut m = menu;
        if siri {
            m = m.item(PopupMenuItem::new("Siri").disabled(off).on_click(press("siri")));
        }
        if control && ios {
            m = m.item(PopupMenuItem::new("Action button").disabled(off).on_click(press("action"))).item(PopupMenuItem::new("Shake").disabled(off).on_click(move |_, _, cx| s3.read(cx).send(json!({"t": "shake"}))));
        }
        m.item(PopupMenuItem::new("Screenshot with marks").on_click(move |_, window, cx| marked(window, cx)))
    }).into_any_element());
    let place = if row { h_flex().w_full().flex_none().flex_wrap().justify_center().gap_1().p_1().bg(cx.theme().background).border_t_1().border_color(cx.theme().border) } else { v_flex().flex_none().h_full().justify_center().gap_2() };
    place.when(!device.is_empty(), |d| d.child(pill().children(device))).child(pill().children(mine))
}
