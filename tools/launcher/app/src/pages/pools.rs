//! The Devices page's pools (core pool.rs: devices kept booted for agents): what each has free, more devices, watches,
//! start and stop, and its members with their holder and time left
use super::*;
use gpui_kit::component::Disableable;
use x86sim_hubapi::Phone;

fn look(m: &Value) -> (&'static str, &'static str) {
    let leased = m["state"] == "leased";
    match () {
        _ if m["hung"] == true => ("Hung", "error"),
        _ if leased && m["parked"] == true => ("Parked", "warning"),
        _ if leased => ("Taken", "info"),
        _ if m["state"] == "resetting" => ("Resetting", "warning"),
        _ if text(&m["phase"]).eq_ignore_ascii_case("off") => ("Off", ""),
        _ if m["ready"] != true => ("Booting", "warning"),
        _ => ("Ready", "success"),
    }
}

fn ids(m: &Value) -> impl Iterator<Item = &str> {
    [m["id"].as_str(), m["watch"]["id"].as_str()].into_iter().flatten()
}

/// Every device in a pool (members and their watches): its pool's name, its entry
pub(super) fn members(pools: &[Value]) -> HashMap<String, (String, Value)> {
    pools.iter().flat_map(|s| all(&s["members"]).iter().flat_map(|m| ids(m).map(|id| (id.to_string(), (text(&s["pool"]), m.clone()))))).collect()
}

impl Pages {
    /// The pools, their members in the page's order (`shown`: the devices that pass its filter)
    pub(super) fn pool_groups(&self, pools: &[Value], shown: &[Phone], filtering: bool, cx: &mut Cx) -> Vec<AnyElement> {
        let rank = |m: &Value| shown.iter().position(|p| ids(m).any(|id| id == p.id));
        pools.iter().filter_map(|s| {
            let (name, members, busy) = (text(&s["pool"]), all(&s["members"]), s["busy"] == true);
            let mut list: Vec<&Value> = members.iter().filter(|m| !filtering || rank(m).is_some()).collect();
            if filtering && list.is_empty() {
                return None;
            }
            list.sort_by_key(|m| rank(m).unwrap_or(usize::MAX));
            let n = members.len();
            let on = members.iter().filter(|m| look(m).0 != "Off").count();
            let leased = members.iter().any(|m| m["state"] == "leased");
            let (room, watch) = (num(&s["room_for"]) > 0.0, !text(&s["watch_model"]).is_empty());
            let mut info = vec![text(&s["model"])];
            if n > 0 {
                info.extend([format!("{} free", num(&s["free"])), format!("{} each", mem(num(&s["cost_mb"])))]);
            }
            let go = |id: &str, name_: &'static str, label: &'static str, about: String, what: &'static str, body: Value, cx: &mut Cx| {
                let path = format!("/api/hub/pools/{}/{what}", net::enc(&name));
                act(format!("{id} {name}"), label, about).icon(icon(name_)).disabled(busy).on_click(cx.listener(move |p, _, window, cx| p.post(path.clone(), body.clone(), "", window, cx)))
            };
            let mut top = vec![muted(info.join(" · "), cx).into_any_element()];
            if busy {
                top.push(badge("info", "Working…").into_any_element());
            }
            top.push(go("pool-add", "plus", "Add", if room { format!("Make it {} devices", n + 1) } else { "No memory for another device".into() }, "up", json!({"n": n + 1, "watch": watch}), cx).disabled(busy || !room).into_any_element());
            if n > 0 && !watch {
                top.push(go("pool-watch", "watch", "Watches", "Give each device a paired watch".into(), "up", json!({"n": n, "watch": true}), cx).into_any_element());
            }
            if n > on {
                top.push(go("pool-start", "play", "Start", "Boot its stopped devices, one at a time, while memory allows".into(), "up", json!({"n": n, "watch": watch}), cx).into_any_element());
            }
            if on > 0 {
                top.push(go("pool-stop", "square", "Stop", if leased { "Taken: release it first".into() } else { "Stop its devices".into() }, "down", json!({}), cx).disabled(busy || leased).into_any_element());
            }
            let rows = if members.is_empty() { vec![plain("No devices", cx)] } else { list.into_iter().map(|m| self.member(&name, m, busy, cx)).collect() };
            Some(section(&format!("{name} · {n}"), top, rows, cx))
        }).collect()
    }

    fn member(&self, pool: &str, m: &Value, busy: bool, cx: &mut Cx) -> AnyElement {
        let ((l, tone), id, phone) = (look(m), text(&m["id"]), text(&m["phone"]));
        let left = m["expires_in_ms"].as_i64().map(|ms| format!(" · {}:{:02} left", ms / 60_000, ms.max(0) / 1000 % 60)).unwrap_or_default();
        let open = id.clone();
        let mut d = h_flex().relative().min_h_11().flex_wrap().px_4().py_1p5().gap_3().hover(|d| d.bg(cx.theme().accent.opacity(0.5))).child(self.place(&id))
            .child(devices::dot(if l == "Off" { "off" } else if m["ready"] == true { "running" } else { "starting" }, cx))
            .child(div().id(SharedString::from(format!("member {id}"))).flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).cursor_pointer().hover(|d| d.underline()).child(phone.clone()).on_click(cx.listener(move |p, _, window, cx| p.open(open.clone(), window, cx))));
        if let Some(w) = m["watch"]["phone"].as_str() {
            d = d.child(h_flex().gap_1().child(icon("watch").xsmall()).child(muted(w.to_string(), cx)));
        }
        if num(&m["memory_mb"]) > 0.0 {
            d = d.child(muted(mem(num(&m["memory_mb"])), cx));
        }
        if let Some(h) = m["holder"].as_str() {
            d = d.child(tip(div().id(SharedString::from(format!("holder {id}"))), format!("Reset on release: {}", m["reset"].as_str().unwrap_or("none"))).child(muted(format!("{h}{left}"), cx)));
        }
        // (the dot already says off or ready)
        if l != "Off" && l != "Ready" {
            d = d.child(tip(div().id(SharedString::from(format!("note {id}"))), text(&m["note"])).child(badge(tone, l)));
        }
        if m["state"] == "leased" {
            let (parked, release) = (m["parked"] == true, format!("/api/hub/pools/{}/release", net::enc(pool)));
            let park = format!("/api/phones/{}/{}", net::enc(&id), if parked { "unpark" } else { "park" });
            d = d.child(act(format!("park {id}"), if parked { "Take back" } else { "Park" }, if parked { "Its holder's again" } else { "Stays with its holder until a take waits; then reset and handed over" }).disabled(busy).on_click(cx.listener(move |p, _, window, cx| p.post(park.clone(), json!({}), "", window, cx))))
                .child(act(format!("release {id}"), "Release", "Give it back now; it is reset as its holder asked").disabled(busy).on_click(cx.listener(move |p, _, window, cx| p.post(release.clone(), json!({"id": id}), "", window, cx))));
        }
        d.into_any_element()
    }
}
