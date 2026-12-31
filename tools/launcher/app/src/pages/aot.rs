//! Pre-translate: a version's image (core share/hub/aot.rs): which version and whose apps, its state with what to do, the
//! run, the options, the parts
use super::*;
use gpui_kit::component::{Disableable, switch::Switch};

impl Pages {
    pub(super) fn pretranslate(&mut self, window: &mut Window, cx: &mut Cx) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let v = self.val("/api/hub/aot");
        if v.is_null() {
            return (vec![], vec![plain("Reading…", cx)]);
        }
        if all(&v["versions"]).is_empty() {
            let get = button("get-version", "download", "Get a version").on_click(cx.listener(|p, _, window, cx| p.go(Route::Versions, window, cx)));
            return (vec![], vec![section("", vec![], vec![Row::new("", "No version yet", "").tail(get).show(cx)], cx)]);
        }
        let (st, p) = (&v["status"], &v["progress"]);
        let s = st.is_object() && st["error"].is_null();
        let n = |k: &str| if s { num(&st[k]) as u64 } else { 0 };
        let (total, need, fresh) = (n("total"), n("stale") + n("missing"), n("up_to_date"));
        let (present, current) = (s && st["image_present"] == true, s && st["image_current"] == true);
        // the installed translator can't use the image: nothing to run here
        let mismatch = v["translator_mismatch"].as_str();
        let (building, auto, paused) = (v["building"] == true, v["auto"] == true, v["paused"] == true);
        let (done, of, state) = (num(&p["chunks_done"]), num(&p["chunks_total"]), p["state"].as_str().unwrap_or(""));
        let redo = format!("{need} of {total} parts to redo");
        let translate = format!("{total} parts to translate");
        let t = cx.theme();
        let (blue, red, green, amber, dim) = (t.info, t.danger, t.success, t.warning, t.muted_foreground);
        let (head, line, tone) = match () {
            _ if building => ("Pre-translating", if of > 0.0 { format!("{done} of {of} parts done") } else { "Getting ready…".into() }, blue),
            _ if mismatch.is_some() => ("Translator outdated", "Not in use".into(), red),
            _ if s && total == 0 => ("Nothing to translate yet", "Start a device first".into(), dim),
            _ if s && current && need == 0 => ("Ready", format!("{total} parts"), green),
            _ if s && need == 0 => ("Almost ready", "Needs Finish".into(), amber),
            _ if s && !auto && present => ("Out of date", redo, amber),
            _ if s && !auto => ("Not translated", translate, dim),
            _ if s && paused => ("Paused", if present { redo } else { translate }, amber),
            _ if s && present => ("Update queued", redo, dim),
            _ if s => ("Queued", translate, dim),
            _ if st["error"].is_string() => ("Couldn't check", String::new(), red),
            _ => ("Checking…", String::new(), dim),
        };
        let empty = s && total == 0;
        let stopped = state == "cancelled" || state == "error";
        let (label, ic, why) = match () {
            _ if mismatch.is_some() => ("Start", "zap", "Reinstall the translator first"),
            _ if empty => ("Start", "zap", "Nothing to translate yet"),
            _ if stopped && need > 0 => ("Continue", "play", "Pick up where the last run stopped"),
            _ if need > 0 && fresh > 0 => ("Update", "refresh-cw", "Translate only what changed"),
            _ if need == 0 && s && !current => ("Finish", "check", "Put the translated parts together"),
            _ if need == 0 && s => ("Up to date", "check", "Nothing to do"),
            _ => ("Start", "zap", "Translate now"),
        };
        let can = mismatch.is_none() && !empty && (need > 0 || (s && !current));
        let (root, device) = (text(&v["root"]), text(&v["device"]));
        let several = all(&v["versions"]).iter().map(|x| text(&x["platform"])).collect::<HashSet<_>>().len() > 1;
        let versions = all(&v["versions"]).iter().map(|x| (text(&x["root"]), if several { format!("{} · {}", match x["platform"].as_str() { Some("tvos") => "tvOS", Some("watchos") => "watchOS", Some("xros") => "visionOS", _ => "iOS" }, text(&x["label"])) } else { text(&x["label"]) })).collect();
        let mut devices = vec![(String::new(), "System only".to_string())];
        devices.extend(all(&v["devices"]).iter().map(|d| (text(&d["dir"]), text(&d["name"]))));
        if !devices.iter().any(|d| d.0 == device) {
            let short = device.rsplit('/').next().unwrap_or("").trim_start_matches("device-a64").trim_start_matches('-').to_string();
            devices.push((device.clone(), if short.is_empty() { "Main device".into() } else { short }));
        }
        let r2 = root.clone();
        let choose = h_flex().w_full().gap_3().flex_wrap()
            .child(div().flex_1().min_w(px(220.)).child(field("Version", "Version to pre-translate", pick("aot-ver", versions, &root, "", building, self.on(cx, |p, r, window, cx| p.post("/api/hub/aot/select", json!({"root": r}), "", window, cx))))))
            .child(div().flex_1().min_w(px(220.)).child(field("Apps from", "Which device's apps and feature choices to follow", pick("aot-from", devices, &device, "", false, self.on(cx, move |p, d, window, cx| p.post("/api/hub/aot/select", json!({"root": r2, "device": d}), "", window, cx))))));
        let post = |what: &'static str, body: Value| move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.post(format!("/api/hub/aot/{what}"), body.clone(), "", window, cx);
        let top = h_flex().flex_wrap().gap_3()
            .child(icon("zap").small().text_color(tone))
            .child(tip(v_flex().id("aot-state").flex_1().min_w(px(140.)), mismatch.unwrap_or("").to_string()).child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(head)).when(!line.is_empty(), |d| d.child(muted(line, cx))))
            .child(button("aot-check", "refresh-cw", if v["checking"] == true { "Checking…" } else { "Check again" }).tooltip("Look at what changed").disabled(v["checking"] == true).on_click(cx.listener(post("refresh", json!({})))))
            .map(|d| if building {
                d.child(button("aot-stop", "x", "Cancel").tooltip(if !v["external"].is_null() { "Stop the run started elsewhere" } else if auto { "Automatic runs pause until the hub restarts" } else { "Stop this run" }).on_click(cx.listener(post("cancel", json!({})))))
            } else {
                d.child(Button::new("aot-redo").small().outline().label("Redo all").tooltip("Translate every part again, from scratch").disabled(empty || mismatch.is_some()).on_click(cx.listener(|p, _, _, cx| p.set("aot-sure", true, cx))))
                    .child(main("aot-go", ic, label).tooltip(why).disabled(!can).on_click(cx.listener(post("start", json!({"full": false})))))
            });
        let ago = |k: &str| ago(num(&p[k]));
        let part = if of > 0.0 { done / of } else { 0.0 };
        let elapsed = span(num(&p["elapsed_ms"]) / 1000.0);
        let run = if !building && state == "done" {
            Some(h_flex().gap_2().child(icon("circle-check").xsmall().text_color(green)).child(tip(div().id("aot-last").flex_1(), text(&p["message"])).child(muted(if of == 0.0 { "Last run · Nothing to do".into() } else { format!("Last run · {} · {elapsed}", plural(done as usize, "part")) }, cx))).child(muted(ago("updated"), cx)))
        } else if building || stopped {
            let what = match state { "planning" => "Looking at what changed…".into(), "assembling" => "Putting it together…".into(), _ => format!("{done} of {of} parts") };
            let when = if building { p["eta_ms"].as_f64().map(|e| format!("about {} left", span(e / 1000.0))).unwrap_or(format!("{elapsed} so far")) } else { format!("{} {}", if state == "cancelled" { "Stopped" } else { "Failed" }, ago("updated")) };
            let now: Vec<String> = all(&p["current"]).iter().map(|c| text(c).rsplit('/').next().unwrap_or("").to_string()).collect();
            Some(v_flex().gap_2().child(h_flex().gap_3().child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(format!("{}%", (part * 100.0).round()))).child(div().flex_1().child(muted(what, cx))).child(muted(when, cx))).child(bar("aot-bar", Some(part)))
                .when(building && !now.is_empty(), |d| d.child(muted(format!("Working on {}", now.join(", ")), cx).truncate()))
                .when(state == "error" && !building, |d| d.child(wrong(text(&p["message"]), cx))))
        } else {
            None
        };
        let cores = num(&v["cores"]).max(1.0) as u64;
        let sure = self.is("aot-sure") && !building;
        let card = v_flex().p_4().gap_3().child(top)
            .when(sure, |d| d.child(h_flex().gap_2().p_2().rounded_md().bg(cx.theme().muted).text_sm().child(div().flex_1().child(format!("Redo all {total} parts? Takes a while on {cores} cores")))
                .child(Button::new("redo-no").small().ghost().label("Keep").on_click(cx.listener(|p, _, _, cx| p.set("aot-sure", false, cx))))
                .child(Button::new("redo-yes").small().primary().label("Redo all").on_click(cx.listener(|p, _, window, cx| { p.set("aot-sure", false, cx); p.post("/api/hub/aot/start", json!({"full": true}), "", window, cx) })))))
            .when(!text(&v["message"]).is_empty(), |d| d.child(wrong(text(&v["message"]), cx)))
            .children(run);
        let mut body = vec![choose.into_any_element(), section("", vec![], vec![card.into_any_element()], cx)];
        if let Some(e) = st["error"].as_str() {
            body.push(wrong(e.to_string(), cx).into_any_element());
        } else if total > 0 {
            let more = n("dropped");
            body.push(muted([format!("{} translated", mem(num(&st["translated_mb"]))), if more > 0 { format!("{more} more parts get ready on first use") } else { String::new() }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "), cx).into_any_element());
        }
        // the cores: a button down, a button up
        let most = num(&v["max_cores"]).max(1.0) as u64;
        let step = |by: i64| { let c = (cores as i64 + by).clamp(1, most as i64); move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.post("/api/hub/aot/options", json!({"cores": c}), "", window, cx) };
        body.push(section("Options", vec![], vec![
            setting("How much", "Common and More follow what devices use; Everything covers it all", seg("aot-scope", &[("hot", "Common"), ("loaded", "More"), ("all", "Everything")], v["scope"].as_str().unwrap_or("hot"), building, self.on(cx, |p, s, window, cx| p.post("/api/hub/aot/options", json!({"scope": s}), "", window, cx)))),
            setting("Speed", "CPU cores", h_flex().gap_2().child(act("cores-less", "−", "Fewer").disabled(building || cores <= 1).on_click(cx.listener(step(-1)))).child(div().w(px(64.)).text_center().text_sm().child(format!("{cores} cores"))).child(act("cores-more", "+", "More").disabled(building || cores >= most).on_click(cx.listener(step(1))))),
            setting("Automatic", "Update on its own after a device stops and every 30 min, while the hub is open · Off: only when you press Start or Update", Switch::new("aot-auto").small().checked(auto).on_click(cx.listener(|p, on: &bool, window, cx| p.post("/api/hub/settings", json!({"aot_auto": on}), "", window, cx)))),
            setting("Skip turned-off features", "", Switch::new("aot-feat").small().checked(v["follow_features"] == true).disabled(building).on_click(cx.listener(|p, on: &bool, window, cx| p.post("/api/hub/aot/options", json!({"follow_features": on}), "", window, cx)))),
        ], cx));
        if total > 0 && st["chunks"].is_array() {
            let q = self.field("aot-q", "Search…", "", window, cx);
            let (find, whole) = (self.typed("aot-q", cx).to_lowercase(), self.is("aot-all"));
            let rows: Vec<AnyElement> = all(&st["chunks"]).iter().filter(|c| (whole || c["state"] != "up-to-date") && (find.is_empty() || text(&c["name"]).to_lowercase().contains(&find))).take(300).map(|c| {
                let (word, tone) = match c["state"].as_str() { Some("up-to-date") => ("Ready", green), Some("stale") => ("Out of date", amber), Some("failed") => ("Failed", red), _ => ("Missing", dim) };
                let (name, why) = (text(&c["name"]), all(&c["reasons"]).iter().map(text).collect::<Vec<_>>());
                tip(h_flex().id(SharedString::from(name.clone())), format!("{name}\n{}", why.join("\n"))).px_4().py_1().gap_3().text_xs()
                    .child(h_flex().w(px(92.)).flex_none().gap_1p5().child(div().size_2().rounded_full().bg(tone)).child(word))
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name.rsplit('/').next().unwrap_or("").to_string()))
                    .child(div().flex_none().child(format!("{:.1} MB", num(&c["slot_mb"]))))
                    .child(div().w(px(240.)).truncate().text_color(dim).child(why.join("; "))).into_any_element()
            }).collect();
            let rows = if rows.is_empty() { vec![plain(if !whole && find.is_empty() { "Everything is ready" } else { "Nothing matches" }, cx)] } else { vec![v_flex().id("aot-parts").max_h(px(420.)).overflow_y_scroll().py_1().children(rows).into_any_element()] };
            let only = Switch::new("aot-only").small().label("Only what needs work").checked(!whole).on_click(cx.listener(|p, on: &bool, _, cx| p.set("aot-all", !*on, cx)));
            body.push(section("Parts", vec![only.into_any_element(), div().w(px(180.)).child(text_input(&q)).into_any_element()], rows, cx));
        }
        (vec![], body)
    }
}
