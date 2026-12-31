//! Setup: the steps to a first device: 1 this computer, 2 Darling, 3 iOS, 4 pre-translate (starts on its own once 2 and
//! 3 are done), 5 Apple's simulator parts (optional), 6 the first device, 7 the app menu entry (AppImage, optional)
use super::*;
use gpui_kit::component::Disableable;

impl Pages {
    /// Pre-translating is part of setup, not a choice: it starts as soon as iOS and Darling are ready
    pub(super) fn setup_took(&mut self, v: &Value, window: &mut Window, cx: &mut Cx) {
        let a = &v["aot"];
        if v["darling"]["ready"] == true && v["ios"]["present"].is_string() && a["built"] != true && a["building"] != true && text(&a["message"]).is_empty() && !self.is("aot-started") {
            self.set("aot-started", true, cx);
            self.post("/api/hub/setup/aot", json!({}), "", window, cx);
        }
    }

    pub(super) fn use_runtime(&mut self, window: &mut Window, cx: &mut Cx) {
        let f = self.typed("runtime", cx);
        if !f.is_empty() {
            self.post("/api/hub/setup/runtime", json!({"path": f}), "", window, cx);
        }
    }

    pub(super) fn use_xcode(&mut self, window: &mut Window, cx: &mut Cx) {
        let f = self.typed("xcode-file", cx);
        if !f.is_empty() && self.val("/api/hub/state")["local"] == true {
            self.post("/api/hub/setup/applesim", json!({"path": f}), "", window, cx);
        }
    }

    fn step(&self, n: u32, title: &str, done: bool, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
        let head = h_flex().px_4().py_2p5().gap_2().bg(cx.theme().muted).text_sm().font_weight(FontWeight::SEMIBOLD)
            .child(icon(if done { "circle-check" } else { "circle" }).small().text_color(if done { cx.theme().success } else { cx.theme().muted_foreground })).child(format!("{n}. {title}"));
        section("", vec![], std::iter::once(head.into_any_element()).chain(rows).collect(), cx)
    }

    pub(super) fn setup(&mut self, window: &mut Window, cx: &mut Cx) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let v = self.val("/api/hub/setup");
        let post = |what: &'static str, body: Value| move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.post(format!("/api/hub/setup/{what}"), body.clone(), "", window, cx);
        let checking = self.sending("/api/hub/setup/recheck");
        let again = button("setup-again", "refresh-cw", if checking { "Checking…" } else { "Check again" }).disabled(checking).on_click(cx.listener(post("recheck", json!({})))).into_any_element();
        if v.is_null() {
            return (vec![again], vec![plain("Checking…", cx)]);
        }
        let local = self.val("/api/hub/state")["local"] == true;
        let once = if local { "Asks for your password once (pkexec)" } else { "This machine only" };
        let mut body = vec![];
        // 1 this computer
        let checks = all(&v["checks"]);
        let mut rows: Vec<AnyElement> = checks.iter().map(|c| {
            let (i, tone, word) = match c["level"].as_str() { Some("ok") => ("circle-check", "success", "Ready"), Some("warn") => ("triangle-exclamation-point", "warning", "Optional"), _ => ("circle-exclamation-point", "error", "Needed") };
            Row::new(i, text(&c["name"]), text(&c["detail"])).about(text(&c["fix"])).tail(badge(tone, word)).show(cx)
        }).collect();
        if rows.is_empty() {
            rows.push(plain("Checking…", cx));
        }
        let t = &v["tools"];
        let packages: Vec<String> = all(&t["plan"]["packages"]).iter().map(text).collect();
        if !packages.is_empty() {
            let (command, manual, busy) = (text(&t["plan"]["command"]), t["plan"]["manual"].as_str(), t["installing"] == true);
            let failed = t["error"].as_str().and_then(|e| e.lines().next());
            let mut r = Row::new("package", "Missing programs", packages.join(" · ")).about(manual.unwrap_or(""));
            if busy {
                r = r.tail(muted("Installing…", cx)).below(muted(text(&t["line"]), cx));
            } else {
                if manual.is_none() {
                    r = r.tail(main("setup-tools", "download", "Install").tooltip(once).disabled(!local).on_click(cx.listener(post("tools", json!({})))));
                }
                if let Some(e) = failed {
                    r = r.below(wrong(format!("Didn't install: {e}"), cx));
                }
                if (manual.is_some() || failed.is_some()) && !command.is_empty() {
                    let c = command.clone();
                    r = r.below(h_flex().gap_2().child(div().flex_1().min_w_0().px_2().py_1().rounded_md().bg(cx.theme().muted).text_xs().child(command)).child(act("setup-copy", "Copy", "").on_click(move |_, window, cx| copy(c.clone(), window, cx))));
                }
            }
            rows.push(r.show(cx));
        }
        body.push(self.step(1, "This computer", !checks.is_empty() && checks.iter().all(|c| c["level"] != "fail"), rows, cx));
        // 2 Darling
        let d = &v["darling"];
        let ready = d["ready"] == true;
        let mut r = Row::new("shield-check", "Darling", text(&d["detail"])).about(text(&d["tip"]));
        if d["installing"] == true {
            r = r.tail(muted("Installing…", cx)).below(muted(text(&d["line"]), cx));
        } else if !ready {
            r = r.tail(if d["can_install"] == true { main("setup-darling", "download", "Install").tooltip(once).disabled(!local).on_click(cx.listener(post("darling", json!({})))) } else { button("setup-darling2", "refresh-cw", "Check again").on_click(cx.listener(post("recheck", json!({})))) });
        }
        if let Some(e) = d["error"].as_str().filter(|_| d["installing"] != true) {
            r = r.below(wrong(format!("Didn't install: {e}"), cx));
        }
        body.push(self.step(2, "Install the simulator host (Darling)", ready, vec![r.show(cx)], cx));
        // 3 iOS
        let i = &v["ios"];
        let (present, build, version) = (i["present"].as_str(), text(&i["build"]), text(&i["version"]));
        let mut r = Row::new("layers", format!("iOS {version}"), present.map(|b| format!("Ready · Build {b}")).unwrap_or("8 GB download · 30 GB unpacked".into())).about(if present.is_none() { "Straight from Apple; each computer gets its own copy" } else { "" });
        if i["fetch"].is_object() {
            r = r.below(self.progress(&i["fetch"], build, cx));
        } else if present.is_none() {
            let f = self.field("runtime", "/path/to/runtimes/ios-27.2-24B8117-arm64", "", window, cx);
            let none = self.typed("runtime", cx).is_empty();
            r = r.tail(main("setup-ios", "download", if i["partial"].is_null() { "Download" } else { "Resume" }).on_click(cx.listener(move |p, _, window, cx| p.fetch(build.clone(), format!("iOS {version}"), window, cx))))
                .below(h_flex().gap_2().child(div().flex_1().child(text_input(&f))).child(Button::new("setup-rt").small().outline().label("Use this folder").tooltip("A runtime already on disk, instead of downloading").disabled(none).on_click(cx.listener(|p, _, window, cx| p.use_runtime(window, cx)))));
        }
        body.push(self.step(3, "Get iOS", present.is_some(), vec![r.show(cx)], cx));
        // 4 pre-translate
        let a = &v["aot"];
        let (built, building, stopped) = (a["built"] == true, a["building"] == true, text(&a["message"]));
        let of = num(&a["progress"]["chunks_total"]);
        let mut r = Row::new("zap", "Faster starts", if built { "Done".into() } else if building { if of > 0.0 { format!("{} of {of} parts", num(&a["progress"]["chunks_done"])) } else { "Getting ready…".into() } } else if !stopped.is_empty() { format!("Stopped: {stopped}") } else { "Waiting for iOS".into() }).about(if building { "Devices already work meanwhile, just slower" } else { "" });
        if building {
            r = r.tail(muted("Translating…", cx));
        } else if !built && !stopped.is_empty() {
            r = r.tail(button("setup-aot", "refresh-cw", "Try again").on_click(cx.listener(post("aot", json!({})))));
        }
        body.push(self.step(4, "Pre-translate", built, vec![r.show(cx)], cx));
        // 5 Apple's simulator parts
        let s = &v["applesim"];
        let parts = s["ok"] == true;
        let mut r = Row::new("hand", "Apple's simulator parts", if parts { format!("Ready · {}", text(&s["detail"])) } else { "x86Sim's own input · From Xcode · free Apple ID".into() }).about("Apple's own SimulatorHID and CoreSimulatorBridge, from Xcode. Without them devices use x86Sim's own (touches, keys, buttons, install, launch and the like work)");
        if s["taking"] == true {
            r = r.tail(muted("Taking…", cx)).below(muted(text(&s["line"]), cx));
        } else if !parts {
            let f = self.field("xcode-file", "/path/to/Xcode.xip, Xcode.app or XcodeSystemResources.pkg", "", window, cx);
            let none = self.typed("xcode-file", cx).is_empty();
            r = r.tail(button("setup-xcode", "download", "Download Xcode").tooltip("Xcode from Apple, then its parts · signs in first when needed").on_click(cx.listener(|p, _, window, cx| p.go(Route::Develop, window, cx))))
                .below(h_flex().gap_2().child(div().flex_1().child(text_input(&f))).child(Button::new("setup-xf").small().outline().label("Use this file").tooltip(if local { "An Xcode already on this machine, instead of downloading" } else { "This machine only" }).disabled(none || !local).on_click(cx.listener(|p, _, window, cx| p.use_xcode(window, cx)))));
            if let Some(e) = s["error"].as_str() {
                r = r.below(wrong(format!("Didn't take them: {e}"), cx));
            }
        }
        body.push(self.step(5, "Apple's simulator parts (optional)", parts, vec![r.show(cx)], cx));
        // 6 the first device
        let n = num(&v["devices"]) as usize;
        let done = |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.send("/api/hub/setup/done", json!({}), window, cx, |p, _, window, cx| p.go(Route::Devices, window, cx));
        let r = Row::new("smartphone", "Device", if n > 0 { format!("{} made", plural(n, "device")) } else { "None yet".into() }).tail(if n > 0 { main("setup-go", "layout-grid", "Go to devices").on_click(cx.listener(done)) } else {
            main("setup-add", "plus", "Add device").disabled(present.is_none() || !ready).when(present.is_none() || !ready, |b| b.tooltip("Steps 2 and 3 first")).on_click(cx.listener(|p, _, window, cx| Pages::dialog(Route::Add, "Add a device", 560., p.hub.clone(), window, cx)))
        });
        body.push(self.step(6, "Your first device", n > 0, vec![r.show(cx)], cx));
        // 7 the app menu
        let m = &v["desktop"];
        if m.is_object() {
            let state = m["state"].as_str().unwrap_or("");
            let mut r = Row::new("app-window", "App menu", match state { "installed" => "Added", "foreign" => "Another entry is there", _ => "Not added" }).about(text(&m["path"]));
            if matches!(state, "installed" | "absent") {
                let on = state == "absent";
                r = r.tail(Button::new("setup-menu").small().outline().label(if on { "Add" } else { "Remove" }).on_click(cx.listener(post("desktop", json!({"on": on})))));
            }
            body.push(self.step(7, "In the app menu (optional)", state == "installed", vec![r.show(cx)], cx));
        }
        if n == 0 {
            body.push(h_flex().child(Button::new("setup-skip").small().ghost().label("Skip setup for now").on_click(cx.listener(done))).into_any_element());
        }
        (vec![again], body)
    }
}
