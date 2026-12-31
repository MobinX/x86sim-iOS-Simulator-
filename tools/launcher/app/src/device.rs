//! The buttons beside a device's screen: its hardware buttons (held as long as they are pressed) and gestures
use crate::assets::icon;
use crate::screen::Screen;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, button::{Button, ButtonVariants}, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit::{prelude::*, *};
use serde_json::{Value, json};

/// A device's buttons: name, icon, what it says, its message (None: a hardware button, held)
type Tool = (&'static str, &'static str, &'static str, Option<Value>);

fn of(platform: &str) -> Vec<Tool> {
    let hw = |n, i, l| (n, i, l, None);
    match platform {
        "tvos" => vec![hw("menu", "chevron-left", "Back"), hw("tv", "tv", "TV"), hw("playpause", "play", "Play / Pause"), hw("volup", "volume-2", "Volume up"), hw("voldown", "volume-1", "Volume down")],
        "watchos" | "xros" => vec![
            hw("home", "house", "Digital Crown: press"),
            ("crown-up", "chevron-up", "Digital Crown: turn up", Some(json!({"t": "crown", "d": -120}))),
            ("crown-down", "chevron-down", "Digital Crown: turn down", Some(json!({"t": "crown", "d": 120}))),
            hw("side", "lock", if platform == "xros" { "Top button" } else { "Side button" }),
        ],
        "ios" => vec![
            hw("home", "house", "Home"),
            hw("lock", "lock", "Lock"),
            hw("volup", "volume-2", "Volume up"),
            hw("voldown", "volume-1", "Volume down"),
            ("app-switcher", "layers", "App Switcher", Some(json!({"t": "sys", "a": "app_switcher"}))),
            ("rotate-left", "rotate-ccw", "Rotate left", Some(json!({"t": "rotate", "dir": "left"}))),
            ("rotate-right", "rotate-cw", "Rotate right", Some(json!({"t": "rotate", "dir": "right"}))),
            ("keyboard", "keyboard", "Software keyboard", Some(json!({"t": "sys", "a": "soft_keyboard"}))),
        ],
        _ => vec![],
    }
}

pub fn tools(screen: &Entity<Screen>, control: bool, row: bool, cx: &App) -> Option<impl IntoElement + use<>> {
    let s = screen.read(cx);
    let (tools, off) = (of(&s.platform()), !s.running());
    if !control || tools.is_empty() {
        return None;
    }
    let place = if row { h_flex().w_full().flex_none().justify_center().p_2().bg(cx.theme().background).border_t_1().border_color(cx.theme().border) } else { v_flex().absolute().right_3().top_0().bottom_0().justify_center() };
    Some(place.child(
        if row { h_flex().gap_1() } else { v_flex().p_1().gap_0p5().rounded_lg().border_1().border_color(cx.theme().border).bg(cx.theme().background) }.children(tools.into_iter().map(|(name, i, label, say)| {
            if let Some(v) = say {
                let s = screen.clone();
                return Button::new(name).small().ghost().icon(icon(i)).tooltip(label).disabled(off).on_click(move |_, _, cx| s.read(cx).send(v.clone())).into_any_element();
            }
            let hold = |down: bool| {
                let s = screen.clone();
                move |cx: &mut App| s.read(cx).send(json!({"t": "button", "n": name, "d": down}))
            };
            let (press, lift, gone) = (hold(true), hold(false), hold(false));
            div().id(name).size_7().flex().items_center().justify_center().rounded_md().cursor_pointer()
                .hover(|d| d.bg(cx.theme().accent))
                .when(off, |d| d.opacity(0.5))
                .child(icon(i).small())
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .when(!off, |d| {
                    d.on_mouse_down(MouseButton::Left, move |_, _, cx| press(cx))
                        .on_mouse_up(MouseButton::Left, move |_, _, cx| lift(cx))
                        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| gone(cx))
                })
                .into_any_element()
        })),
    ))
}
