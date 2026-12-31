//! Versions: the iOS / tvOS / watchOS / visionOS runtimes on this computer and what Apple offers, with each download
use super::*;
use gpui_kit::component::{Disableable, switch::Switch};

impl Pages {
    pub(super) fn fetch(&mut self, build: String, label: String, window: &mut Window, cx: &mut Cx) {
        self.post("/api/hub/runtimes/fetch", json!({"build": build, "label": label}), "", window, cx);
    }

    /// A download under its row: how far, how fast, how long still, Cancel
    pub(super) fn progress(&self, f: &Value, build: String, cx: &mut Cx) -> AnyElement {
        let line = match (f["phase"].as_str().unwrap_or(""), f["total_bytes"].as_f64()) {
            ("downloading", Some(t)) if t > 0.0 => {
                let speed = f["speed"].as_f64().filter(|s| *s > 0.0).map(|s| format!(" · {} MB/s", (s / 1e6).round())).unwrap_or_default();
                let left = f["eta_ms"].as_f64().map(|e| format!(" · about {} left", span(e / 1000.0))).unwrap_or_default();
                format!("{} of {}{speed}{left}", gb(num(&f["done_bytes"])), gb(t))
            }
            _ => fetching(f),
        };
        v_flex().gap_1p5()
            .child(h_flex().gap_2().child(div().flex_1().child(muted(line, cx))).child(act(format!("cancel {build}"), "Cancel", "Stop the download; what's downloaded is kept").on_click(cx.listener(move |p, _, window, cx| p.post("/api/hub/runtimes/cancel", json!({"build": build}), "Download stopped", window, cx)))))
            .child(bar("fetch", f["pct"].as_f64().filter(|_| f["phase"] == "downloading").map(|p| p / 100.0)))
            .into_any_element()
    }

    pub(super) fn versions(&mut self, cx: &mut Cx) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let v = self.val(&format!("/api/hub/runtimes{}", if self.is("betas") { "?betas=1" } else { "" }));
        let checking = v["checking"] == true;
        let check = button("ver-check", "refresh-cw", if checking { "Checking…" } else { "Check for updates" }).tooltip("Ask Apple for its current list").disabled(v.is_null() || checking).on_click(cx.listener(|p, _, window, cx| p.post("/api/hub/runtimes/check", json!({}), "", window, cx)));
        let mut here = vec![];
        for r in all(&v["installed"]) {
            let (build, title, present, partial) = (text(&r["build"]), text(&r["title"]), r["present"] == true, r["partial"].as_f64());
            let mut parts = vec![text(&r["scope"]), format!("Build {build}"), plural(num(&r["devices"]) as usize, "device")];
            parts.extend(r["translated"].as_f64().map(|t| format!("{:.1} GB translated", t / 1e9)));
            parts.retain(|s| !s.is_empty());
            let mut line = Row::new("", title.clone(), parts.join(" · "));
            let loading = r["fetch"].is_object();
            if present {
                let (root, b, t) = (r["root"].clone(), build.clone(), title.clone());
                line = line.tail(button(format!("aot {build}"), "zap", "Pre-translate").tooltip("Get this version's apps ready ahead of time").on_click(cx.listener(move |p, _, window, cx| p.send("/api/hub/aot/select", json!({"root": root}), window, cx, |p, _, window, cx| p.go(Route::Pretranslate, window, cx)))))
                    .tail(button(format!("del {build}"), "trash", "Delete").tooltip("Delete this version (asks first)").on_click(cx.listener(move |p, _, window, cx| Pages::dialog(Route::Delete { build: b.clone(), title: t.clone() }, format!("Delete {t}?"), 560., p.hub.clone(), window, cx))));
            } else if !loading {
                let (b, t, b2) = (build.clone(), title.clone(), build.clone());
                line = line.tail(badge("warning", if partial.is_some() { "Stopped" } else { "Files missing" }))
                    .tail(main(format!("get {build}"), "download", if partial.is_some() { "Resume" } else { "Download" }).on_click(cx.listener(move |p, _, window, cx| p.fetch(b.clone(), t.clone(), window, cx))));
                if let Some(so_far) = partial {
                    let hub = cx.entity();
                    line = line.tail(button(format!("drop {build}"), "trash", "Discard").tooltip("Delete what was downloaded").on_click(move |_, window, cx| {
                        let (hub, b) = (hub.clone(), b2.clone());
                        window.open_alert_dialog(cx, move |a, _, _| {
                            let (hub, b) = (hub.clone(), b.clone());
                            a.title(format!("Discard the {} downloaded so far?", gb(so_far))).confirm().ok_text("Discard").on_ok(move |_, window, cx| { hub.update(cx, |p, cx| p.post("/api/hub/runtimes/discard", json!({"build": b}), "Discarded", window, cx)); true })
                        });
                    })).below(muted(match r["total_gb"].as_f64() { Some(t) => format!("{:.1} of {t:.1} GB", so_far / 1e9), None => gb(so_far) }, cx));
                }
            }
            if loading {
                line = line.below(self.progress(&r["fetch"], build, cx));
            }
            here.push(line.show(cx));
        }
        if here.is_empty() {
            here.push(plain(if v.is_null() { "Reading…" } else { "No version yet" }, cx));
        }
        let c = &v["catalogue"];
        let mut apple = vec![];
        for x in all(&c["items"]) {
            let (build, title, need) = (text(&x["build"]), text(&x["title"]), num(&x["need"]) as usize);
            let mut parts = vec![text(&x["scope"]), format!("Build {build} · {:.1} GB download", num(&x["gb"]))];
            if need > 0 {
                parts.push(format!("{} need{} it", plural(need, "device"), if need == 1 { "s" } else { "" }));
            }
            parts.retain(|s| !s.is_empty());
            let mut line = Row::new("cloud-download", title.clone(), parts.join(" · "));
            if x["fetch"].is_object() {
                line = line.below(self.progress(&x["fetch"], build, cx));
            } else {
                line = line.tail(made(need > 0, format!("get {build}"), "download", "Download").on_click(cx.listener(move |p, _, window, cx| p.fetch(build.clone(), title.clone(), window, cx))));
            }
            apple.push(line.show(cx));
        }
        if apple.is_empty() {
            apple.push(plain(if c.is_null() { "Asking Apple…" } else if c["empty"] == true { "Couldn't reach Apple" } else { "Nothing new" }, cx));
        }
        let hidden = num(&c["hidden_betas"]) as usize;
        if !self.is("betas") && hidden > 0 {
            apple.push(plain(format!("{} hidden", plural(hidden, "beta")), cx));
        }
        let betas = Switch::new("betas").small().label("Show betas").tooltip(all(&c["notes"]).iter().map(text).collect::<Vec<_>>().join("\n\n")).checked(self.is("betas")).on_click(cx.listener(|p, on: &bool, _, cx| p.set("betas", *on, cx)));
        (vec![check.into_any_element()], vec![section("On this computer", vec![], here, cx), section("Available from Apple", vec![betas.into_any_element()], apple, cx)])
    }

    /// Delete a version: what uses it, how much goes
    pub(super) fn deleting(&mut self, build: &str, cx: &mut Cx) -> Vec<AnyElement> {
        let p = self.val(&self.plan_path());
        let users = all(&p["devices"]);
        let blocker = p["blocker"].as_str();
        let busy = self.sending("/api/hub/runtimes/delete");
        let off = !p.is_object() || p["failed"].is_string() || blocker.is_some() || busy;
        let (rt, caches) = (num(&p["runtime_bytes"]), num(&p["caches_bytes"]));
        let go = |everything: bool, build: String| move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.send("/api/hub/runtimes/delete", json!({"build": build, "all": everything}), window, cx, |_, v, window, cx| { window.close_dialog(cx); toast(v["message"].as_str().unwrap_or("Deleted").to_string(), window, cx) });
        let (b, some) = (build.to_string(), p.is_object());
        vec![
            v_flex().gap_2().text_sm()
                .when(!some, |d| d.child(muted("Measuring…", cx)))
                .children(p["failed"].as_str().map(|e| wrong(e.to_string(), cx)))
                .when(!users.is_empty(), |d| d.child(tip(div().id("used-by"), "They can't start until it is downloaded again").child(format!("Used by {}", users.iter().map(|u| text(&u["name"])).collect::<Vec<_>>().join(", ")))))
                .children(blocker.map(|w| h_flex().gap_2().text_xs().text_color(cx.theme().warning).child(div().flex_1().child(w.to_string())).when(users.iter().any(|u| u["state"] != "off"), |d| d.child(act("stop-users", "Stop them", "").on_click(cx.listener(move |p, _, window, cx| p.post("/api/hub/runtimes/stop-devices", json!({"build": b}), "Stopping", window, cx)))))))
                .into_any_element(),
            h_flex().justify_end().gap_2()
                .child(Button::new("del-no").small().outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                .child(Button::new("del-one").small().outline().danger().label(if some { format!("Version only · {}", gb(rt)) } else { "Version only".into() }).tooltip("Pre-translated code stays, so a new download starts fast").disabled(off).on_click(cx.listener(go(false, build.into()))))
                .child(Button::new("del-all").small().danger().label(if busy { "Deleting…".into() } else if some { format!("Everything · {}", gb(rt + caches)) } else { "Everything".into() }).tooltip("Also its pre-translated code and caches; data other versions use stays").disabled(off).on_click(cx.listener(go(true, build.into()))))
                .into_any_element(),
        ]
    }
}
