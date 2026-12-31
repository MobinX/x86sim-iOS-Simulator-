//! The pages' building blocks: folds, labelled fields, choices, facts. Explanations are tooltips, never text on screen.
use crate::assets::icon;
use gpui_kit::component::{ActiveTheme, Disableable, Selectable, Sizable, WindowExt, button::{Button, ButtonGroup, ButtonVariants}, h_flex, menu::{DropdownMenu, PopupMenuItem}, notification::Notification, tag::Tag, tooltip::Tooltip, v_flex};
use gpui_kit::{prelude::*, *};
use serde_json::Value;

pub fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

pub fn all(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], |a| a)
}

pub fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// Megabytes as people read them
pub fn mem(mb: f64) -> String {
    if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{} MB", mb.round()) }
}

/// A time span: 45 s, 12 min, 3 h 5 min, 2 d 4 h
pub fn span(s: f64) -> String {
    let s = s.max(0.0) as u64;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        3600..86400 => format!("{} h {} min", s / 3600, s % 3600 / 60),
        _ => format!("{} d {} h", s / 86400, s % 86400 / 3600),
    }
}

pub fn toast(s: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(Notification::info(s), cx);
}

pub fn failed(s: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(Notification::error(s), cx);
}

pub fn copy(s: String, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(s));
    toast("Copied", window, cx);
}

/// `d` with an explanation shown while the pointer rests on it
pub fn tip(d: Stateful<Div>, s: impl Into<SharedString>) -> Stateful<Div> {
    let s: SharedString = s.into();
    if s.is_empty() { d } else { d.tooltip(move |window, cx| Tooltip::new(s.clone()).build(window, cx)) }
}

fn id_of(s: &str) -> ElementId {
    ElementId::Name(s.to_string().into())
}

pub fn muted(s: impl Into<SharedString>, cx: &App) -> Div {
    div().text_xs().text_color(cx.theme().muted_foreground).child(s.into())
}

/// A label over its control
pub fn field(label: &str, about: &str, control: impl IntoElement) -> Div {
    v_flex().gap_1p5().child(tip(div().id(id_of(&format!("field {label}"))).text_xs().font_weight(FontWeight::MEDIUM), about.to_string()).child(label.to_string())).child(control)
}

/// A label beside its control
pub fn row(label: &str, about: &str, control: impl IntoElement) -> Div {
    h_flex().gap_2().py_0p5().child(tip(div().id(id_of(&format!("row {label}"))).flex_1().min_w_0().truncate().text_sm(), about.to_string()).child(label.to_string())).child(control)
}

/// A fact: what, its value, where it comes from
pub fn kv(k: &str, v: impl Into<SharedString>, about: &str, cx: &App) -> Div {
    let v: SharedString = v.into();
    h_flex().items_start().gap_3().text_sm().child(div().w(px(104.)).flex_none().text_color(cx.theme().muted_foreground).child(k.to_string())).child(tip(div().id(id_of(&format!("kv {k}"))).flex_1().min_w_0(), about.to_string()).child(v))
}

pub fn badge(tone: &str, s: impl Into<SharedString>) -> Tag {
    match tone { "error" => Tag::danger(), "warning" => Tag::warning(), "success" => Tag::success(), "info" => Tag::info(), _ => Tag::secondary() }.small().child(s.into())
}

/// One of a few: value, label
pub fn seg(id: &str, items: &[(&str, &str)], value: &str, off: bool, on: impl Fn(&str, &mut Window, &mut App) + 'static) -> ButtonGroup {
    let values: Vec<String> = items.iter().map(|i| i.0.to_string()).collect();
    ButtonGroup::new(id_of(id)).outline().small().disabled(off).children(items.iter().map(|(v, l)| Button::new(id_of(&format!("{id} {v}"))).label(l.to_string()).selected(*v == value))).on_click(move |picked: &Vec<usize>, window, cx| {
        if let Some(v) = picked.first().and_then(|i| values.get(*i)) {
            on(v, window, cx);
        }
    })
}

/// One of many, from a menu: value, label
pub fn pick(id: &str, items: Vec<(String, String)>, value: &str, placeholder: &str, off: bool, on: impl Fn(&str, &mut Window, &mut App) + 'static) -> AnyElement {
    let (on, value) = (std::rc::Rc::new(on), value.to_string());
    let shown = items.iter().find(|i| i.0 == value).map(|i| i.1.clone()).unwrap_or_else(|| placeholder.to_string());
    Button::new(id_of(id)).outline().small().disabled(off).label(shown).dropdown_caret(true).dropdown_menu(move |menu, _, _| {
        items.iter().fold(menu.scrollable(true).max_h(px(360.)), |m, (v, l)| {
            let (on, v2) = (on.clone(), v.clone());
            m.item(PopupMenuItem::new(l.clone()).checked(*v == value).on_click(move |_, window, cx| on(&v2, window, cx)))
        })
    })
    .into_any_element()
}

/// A small button
pub fn act(id: impl Into<SharedString>, label: impl Into<SharedString>, about: impl Into<SharedString>) -> Button {
    let about: SharedString = about.into();
    Button::new(ElementId::Name(id.into())).outline().xsmall().label(label).when(!about.is_empty(), |b| b.tooltip(about))
}

/// A tool: an icon, named by its tooltip
pub fn tool(id: impl Into<SharedString>, name: &str, label: impl Into<SharedString>) -> Button {
    Button::new(ElementId::Name(id.into())).ghost().small().icon(icon(name)).tooltip(label)
}

/// A hardware button: held on the device as long as it is pressed here
pub fn hold(id: impl Into<SharedString>, name: &str, label: impl Into<SharedString>, off: bool, cx: &App, press: impl Fn(bool, &mut App) + 'static) -> Stateful<Div> {
    let press = std::rc::Rc::new(press);
    let (a, b, c) = (press.clone(), press.clone(), press);
    tip(div().id(ElementId::Name(id.into())), label).size_7().flex().items_center().justify_center().rounded_md().cursor_pointer()
        .hover(|d| d.bg(cx.theme().accent)).active(|d| d.bg(cx.theme().border))
        .child(icon(name).small())
        .when(off, |d| d.opacity(0.5))
        .when(!off, |d| d.on_mouse_down(MouseButton::Left, move |_, _, cx| a(true, cx)).on_mouse_up(MouseButton::Left, move |_, _, cx| b(false, cx)).on_mouse_up_out(MouseButton::Left, move |_, _, cx| c(false, cx)))
}

fn now() -> f64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// How long ago a time (Unix seconds) was
pub fn ago(t: f64) -> String {
    format!("{} ago", span(now() - t))
}

/// How long a link lasts still
pub fn left(t: f64) -> String {
    format!("for {}", span(t - now()))
}
