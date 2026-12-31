//! Resource limits (core limits.rs, docs/LIMITS.md): the Devices page's line, who waits for room, Settings › Limits
use super::*;
use gpui_kit::component::Disableable;

const HOST: [(&str, &str); 5] = [("X86SIM_MAX_DEVICES", "Devices at once"), ("X86SIM_COUNT_WATCHES", "Count watches"), ("X86SIM_MIN_FREE_MEM", "Free memory to boot"), ("X86SIM_MAX_LOAD", "Load to boot"), ("X86SIM_TOTAL_MEM_MAX", "Memory, all devices")];
const EACH: [(&str, &str); 4] = [("X86SIM_MEM_MAX", "Memory per device"), ("X86SIM_CPU_QUOTA", "CPU per device"), ("X86SIM_CPU_WEIGHT", "CPU weight"), ("X86SIM_IO_MAX", "Disk per device")];

fn mbs(mb: f64) -> String {
    format!("{:.1} GB", mb / 1024.0)
}

/// "Host: 2 of 3 running · 6.1 GB free · load 12.0", and what is behind it
fn summary(st: &Value) -> (String, String) {
    let (l, u) = (&st["limits"], &st["usage"]);
    let (max, n, free, load) = (num(&l["max_devices"]), num(&u["devices"]), num(&u["mem_available_mb"]), num(&u["load1"]));
    let of = if max > 0.0 { format!(" of {max}") } else { String::new() };
    let need = |v: &Value, f: &dyn Fn(f64) -> String| v.as_f64().filter(|m| *m > 0.0).map(f).unwrap_or_default();
    let mut t = vec![
        format!("Devices running {n}{of}{}", if l["count_watches"] == false { " (watches not counted)" } else { "" }),
        format!("Free memory {}{}", mbs(free), need(&l["min_free_mb"], &|m| format!(", boot needs {}", mbs(m)))),
        format!("Load {load:.1}{} ({} CPUs)", need(&l["max_load"], &|m| format!(", boot needs under {m}")), num(&u["nproc"])),
    ];
    if let Some(m) = l["total_mem_max"].as_str().filter(|t| !t.is_empty()) {
        t.push(format!("All devices {} of {m}", mbs(num(&u["slice"]["memory_current"]) / 1048576.0)));
    }
    let why: Vec<String> = all(&st["reasons"]).iter().map(text).collect();
    t.push(if why.is_empty() { "Boot now: yes".into() } else { format!("Boot now: no · {}", why.join(" · ")) });
    (format!("Host: {n}{of} running · {} free · load {load:.1}", mbs(free)), t.join("\n"))
}

impl Pages {
    pub(super) fn limits_line(&self, cx: &mut Cx) -> Option<AnyElement> {
        let v = self.val("/api/limits");
        if !v["status"].is_object() {
            return None;
        }
        let (line, about) = summary(&v["status"]);
        let owner = v["owner"] == true;
        Some(tip(div().id("limits-line"), about).when(owner, |d| d.cursor_pointer().on_click(cx.listener(|p, _, window, cx| p.go(Route::Settings, window, cx)))).child(badge(if v["status"]["can_boot"] == false { "warning" } else { "" }, line)).into_any_element())
    }

    /// The boots and pool takes that wait for room, in the order they get it
    pub(super) fn waiting(&self, cx: &mut Cx) -> Option<AnyElement> {
        let v = self.val("/api/limits");
        let list = all(&v["status"]["waiting"]);
        if list.is_empty() {
            return None;
        }
        let owner = v["owner"] == true;
        let rows = list.iter().map(|w| {
            let (id, holder) = (text(&w["id"]), text(&w["holder"]));
            let phones = all(&w["phones"]).iter().map(text).collect::<Vec<_>>().join(" + ");
            let s = num(&w["waited_ms"]) as i64 / 1000;
            let group = w["group"].as_str().filter(|g| *g != holder).map(|g| format!(" · {g}")).unwrap_or_default();
            let go = |what: &'static str, id: String| move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.post(format!("/api/queue/{}/{what}", net::enc(&id)), json!({}), "", window, cx);
            let mut r = Row::new("hourglass", if phones.is_empty() { format!("Pool {}", text(&w["pool"])) } else { phones }, format!("{holder}{group} · {} · {}:{:02}", text(&w["priority"]), s / 60, s % 60));
            if w["front"] == true {
                r = r.tail(badge("info", "First"));
            }
            if owner {
                if w["front"] != true {
                    r = r.tail(act(format!("front {id}"), "First", "Gets the next room").on_click(cx.listener(go("front", id.clone()))));
                }
                r = r.tail(act(format!("cancel {id}"), "Cancel", "Ends its wait").on_click(cx.listener(go("cancel", id))));
            }
            r.show(cx)
        }).collect();
        Some(section("Waiting", vec![muted(list.len().to_string(), cx).into_any_element()], rows, cx))
    }

    /// Settings › Limits: ~/.config/x86sim/limits.env
    pub(super) fn limits_section(&mut self, window: &mut Window, cx: &mut Cx) -> Option<AnyElement> {
        let v = self.val("/api/limits");
        if v["owner"] != true {
            return None;
        }
        let (line, about) = summary(&v["status"]);
        let (config, set) = (&v["config"], &v["settings"]);
        const WATCHES: &str = "X86SIM_COUNT_WATCHES";
        let mut changed = serde_json::Map::new();
        let mut group = |p: &mut Pages, title: &str, keys: &[(&str, &str)], window: &mut Window, cx: &mut Cx| {
            let fields: Vec<AnyElement> = keys.iter().map(|(k, label)| {
                let (was, d) = (text(&config[*k]), &set[*k]);
                // "0" devices at once is no limit
                let usual = d["default"].as_str().filter(|s| !s.is_empty() && !(*k == "X86SIM_MAX_DEVICES" && *s == "0")).unwrap_or("none");
                let about = format!("{} · {k}", text(&d["tip"]));
                let (now, control) = if *k == WATCHES {
                    let now = p.chosen.get(WATCHES).cloned().unwrap_or(was.clone());
                    (now.clone(), pick("lim-watches", [("", "Default (yes)"), ("1", "Yes"), ("0", "No")].map(|(v, l)| (v.to_string(), l.to_string())).to_vec(), &now, "", false, p.chooses(WATCHES, cx)))
                } else {
                    let i = p.field(&format!("lim {k}"), usual, &was, window, cx);
                    (p.typed(&format!("lim {k}"), cx), text_input(&i).into_any_element())
                };
                if now != was.trim() {
                    changed.insert(k.to_string(), json!(now));
                }
                div().w(px(230.)).child(field(label, &about, control)).into_any_element()
            }).collect();
            v_flex().p_4().gap_3().child(muted(title.to_string(), cx).font_weight(FontWeight::MEDIUM)).child(h_flex().items_start().flex_wrap().gap_4().children(fields)).into_any_element()
        };
        let (a, b) = (group(self, "Host", &HOST, window, cx), group(self, "Per device", &EACH, window, cx));
        let (dirty, saving) = (!changed.is_empty(), self.sending("/api/limits"));
        let foot = h_flex().px_4().py_2p5().gap_2().when(dirty, |d| d.child(badge("warning", "Unsaved"))).child(div().flex_1())
            .when(dirty, |d| d.child(Button::new("lim-reset").small().ghost().label("Reset").on_click(cx.listener(|p, _, _, cx| { p.inputs.retain(|k, _| !k.starts_with("lim ")); p.chosen.remove(WATCHES); cx.notify() }))))
            .child(made(dirty, "lim-save", "check", if saving { "Saving…" } else { "Save" }).tooltip("~/.config/x86sim/limits.env · x86sim.env and the environment override it").disabled(!dirty || saving).on_click(cx.listener(move |p, _, window, cx| p.post("/api/limits", Value::Object(changed.clone()), "Limits saved", window, cx))));
        Some(section("Limits", vec![tip(div().id("lim-now"), about).child(badge("", line)).into_any_element()], vec![a, b, foot.into_any_element()], cx))
    }
}
