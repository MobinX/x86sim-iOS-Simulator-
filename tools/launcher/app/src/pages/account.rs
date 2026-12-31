//! The Apple Account, one sign-in wherever the hub needs it: Settings › Apple Account and Develop's Download Xcode.
//! Apple's SDK terms (I agree, once), the Apple ID and password, the two-factor code or a choice, done. The password
//! goes to this machine's own hub only (core share/hub/account.rs), which turns it into Apple's SRP proof and never
//! keeps it; the field is emptied as it is sent.
use super::*;
use gpui_kit::component::{Disableable, input::InputContentType, switch::Switch};

const PATH: &str = "/api/hub/account";

impl Pages {
    fn account(&mut self, what: &str, body: Value, window: &mut Window, cx: &mut Cx) {
        self.send(format!("{PATH}/{what}"), body, window, cx, |p, v, window, cx| {
            if v.is_object() {
                p.account_took(&v, window, cx);
                p.data.insert(PATH.into(), Rc::new(v));
            }
        });
    }

    /// A sign-in that was running has ended well: the hub closes it then
    pub(super) fn account_took(&mut self, v: &Value, window: &mut Window, cx: &mut Cx) {
        let was = self.val(PATH);
        if was["run"].is_object() && was["run"]["done"].is_null() && v["run"].is_null() && v["status"]["signed_in"] == true {
            toast("Signed in to the Apple Account", window, cx);
        }
    }

    pub(super) fn login(&mut self, xtool_only: bool, window: &mut Window, cx: &mut Cx) {
        let id = self.typed("acct-id", cx);
        let pw = self.inputs.get("acct-pw").map(|i| i.read(cx).value().to_string()).unwrap_or_default();
        if id.is_empty() || pw.is_empty() {
            return;
        }
        self.fill("acct-pw", "", window, cx);
        self.set("acct-form", false, cx);
        self.set("xtool-form", false, cx);
        self.account("login", json!({"apple_id": id, "password": pw, "signing": true, "signing_only": xtool_only}), window, cx);
    }

    pub(super) fn code(&mut self, window: &mut Window, cx: &mut Cx) {
        let c = self.typed("acct-code", cx);
        if !c.is_empty() {
            self.fill("acct-code", "", window, cx);
            self.account("code", json!({"code": c}), window, cx);
        }
    }

    /// The last digit sends it
    pub(super) fn code_typed(&mut self, window: &mut Window, cx: &mut Cx) {
        let n = self.val(PATH)["run"]["waiting"]["code"]["length"].as_u64().filter(|n| *n > 0).unwrap_or(6);
        if self.typed("acct-code", cx).chars().filter(char::is_ascii_digit).count() as u64 == n {
            self.code(window, cx);
        }
    }

    /// The sign-in's steps: the terms, a running sign-in (its line, the code, a choice), its error, or the form
    fn sign_in(&mut self, v: &Value, form: bool, window: &mut Window, cx: &mut Cx) -> Vec<AnyElement> {
        let terms = &v["terms"];
        if text(&terms["accepted"]).is_empty() {
            let url = text(&terms["url"]);
            return vec![Row::new("shield-check", "Apple's SDK terms", "Apple-branded computers only").about(text(&terms["text"]))
                .tail(button("terms-read", "book-open", "Read").on_click(move |_, _, cx| cx.open_url(&url)))
                .tail(Button::new("terms-agree").small().primary().label("I agree").on_click(cx.listener(|p, _, window, cx| p.account("agree", json!({}), window, cx)))).show(cx)];
        }
        let run = &v["run"];
        if run.is_object() {
            let (code, choice, over) = (&run["waiting"]["code"], &run["waiting"]["choice"], !run["done"].is_null());
            let mut r = Row::new("log-in", "Signing in", run["last"].as_str().unwrap_or("Contacting Apple…"));
            if over {
                r = r.tail(act("acct-close", "Close", "").on_click(cx.listener(|p, _, window, cx| p.account("dismiss", json!({}), window, cx))));
            }
            if code.is_object() {
                let input = self.field("acct-code", "000000", "", window, cx);
                let what = match code["sent"].as_str() { Some("sms") => format!("Code texted to {}", text(&code["sms_to"])), Some("xtool") => "Code for xtool's sign-in".into(), _ => "Code from your Apple devices".into() };
                let phones = if code["sent"] == "xtool" { vec![] } else { all(&code["phones"]).to_vec() };
                r = r.below(v_flex().gap_2().p_3().rounded_md().bg(cx.theme().muted)
                    .when(code["retry"] == true, |d| d.child(wrong("Wrong code", cx)))
                    .child(field(&what, "", h_flex().gap_2().child(div().w(px(150.)).child(text_input(&input).content_type(InputContentType::OneTimeCode))).child(Button::new("acct-verify").small().primary().label("Verify").on_click(cx.listener(|p, _, window, cx| p.code(window, cx))))))
                    .when(!phones.is_empty(), |d| d.child(h_flex().gap_2().flex_wrap().child(muted("Text it to", cx)).children(phones.iter().map(|x| { let id = x["id"].clone(); act(format!("sms {id}"), text(&x["number"]), "").on_click(cx.listener(move |p, _, window, cx| p.account("code", json!({"sms": id}), window, cx))) })))));
            } else if choice.is_object() {
                r = r.below(v_flex().gap_2().p_3().rounded_md().bg(cx.theme().muted).child(div().text_xs().font_weight(FontWeight::MEDIUM).child(text(&choice["title"])))
                    .child(h_flex().gap_2().flex_wrap().children(all(&choice["options"]).iter().enumerate().map(|(i, o)| act(format!("choice {i}"), text(o), "").on_click(cx.listener(move |p, _, window, cx| p.account("choice", json!({"i": i}), window, cx)))))));
            } else if !over {
                r = r.below(bar("acct-bar", None));
            } else if let Some(e) = run["error"].as_str() {
                r = r.below(wrong(e.to_string(), cx));
            }
            return vec![r.show(cx)];
        }
        if !form {
            return vec![];
        }
        let known = if v["status"]["signed_in"] == true { text(&v["status"]["apple_id"]) } else { text(&v["apple_id"]) };
        let id = self.field("acct-id", "you@example.com", &known, window, cx);
        let pw = self.field("acct-pw", "", "", window, cx);
        let xtool = self.is("xtool-form");
        let ready = !self.typed("acct-id", cx).is_empty() && !self.typed("acct-pw", cx).is_empty();
        let expired = v["status"]["signed_in"] == true;
        vec![v_flex().p_4().gap_3()
            .child(h_flex().gap_3().flex_wrap()
                .child(div().flex_1().min_w(px(200.)).child(field("Apple ID", "Any free Apple ID", text_input(&id).content_type(InputContentType::Username))))
                .child(div().flex_1().min_w(px(200.)).child(field("Password", "Sent only to this machine's x86Sim, which turns it into Apple's SRP proof; never stored or logged", text_input(&pw).content_type(InputContentType::Password)))))
            .child(h_flex().justify_end().child(main("acct-login", "log-in", if xtool { "Sign in xtool" } else if expired { "Sign in again" } else { "Sign in" }).disabled(!ready).on_click(cx.listener(move |p, _, window, cx| p.login(xtool, window, cx)))))
            .into_any_element()]
    }

    fn check(&self, id: &'static str, checking: bool, cx: &mut Cx) -> AnyElement {
        button(id, "refresh-cw", if checking { "Checking…" } else { "Check" }).tooltip("Ask Apple whether the session still works").disabled(checking).on_click(cx.listener(|p, _, window, cx| p.account("check", json!({}), window, cx))).into_any_element()
    }

    /// Settings › Apple Account
    pub(super) fn account_section(&mut self, window: &mut Window, cx: &mut Cx) -> AnyElement {
        let v = self.val(PATH);
        let st = &v["status"];
        if v.is_null() {
            return section("Apple Account", vec![], vec![plain("Checking the Apple Account…", cx)], cx);
        }
        let known = !st.is_null();
        let sound = known && st["error"].is_null();
        let checking = v["checking"] == true || self.sending("/api/hub/account/check");
        let (signed, expired) = (sound && st["signed_in"] == true, sound && (st["session_ok"] == false || st["expired"] == true));
        let (downloads, signing) = (sound && st["downloads"] == "ok", sound && st["signing_ok"] == true);
        let agreed = text(&v["terms"]["accepted"]);
        let running = v["run"].is_object() && v["run"]["done"].is_null();
        let mut top = vec![];
        if sound && !running {
            if agreed.is_empty() { top.push(badge("warning", "Terms not agreed").into_any_element()) } else if !signed { top.push(badge("", "Not signed in").into_any_element()) } else if expired { top.push(badge("warning", "Expired").into_any_element()) }
        }
        top.push(self.check("acct-check", checking, cx));
        let form = !agreed.is_empty() && (!signed || expired || self.is("acct-form") || self.is("xtool-form"));
        let mut rows = vec![];
        if let Some(e) = st["error"].as_str() {
            rows.push(div().px_4().py_3().child(wrong(e.to_string(), cx)).into_any_element());
        }
        if signed {
            let mut r = Row::new(if expired { "user-round" } else { "user-round-check" }, text(&st["apple_id"]), format!("Signed in {}", text(&st["signed_in_on"]))).about(if st["store"] == "keyring" { "Kept in the Secret Service keyring" } else { "Kept in a 0600 file in ~/.config/x86sim" });
            if !form && !running {
                r = if !expired && !signing { r.tail(Button::new("acct-xtool").small().outline().label("Sign in xtool").tooltip("Signing (xtool) with this Apple ID: device builds and installs").on_click(cx.listener(|p, _, _, cx| p.set("xtool-form", true, cx)))) } else { r.tail(Button::new("acct-again").small().outline().label("Sign in again").on_click(cx.listener(|p, _, _, cx| p.set("acct-form", true, cx)))) };
            }
            rows.push(r.tail(Button::new("acct-out").small().outline().label("Sign out").tooltip("Forgets the session; xtool's sign-in stays").on_click(cx.listener(|p, _, window, cx| p.account("logout", json!({}), window, cx)))).show(cx));
        }
        if known {
            let said = text(&st["downloads"]);
            let word = if downloads { "Ready" } else if !signed { "Sign-in needed" } else if expired { "Sign in again" } else if checking || said.starts_with("not checked") { "Not checked" } else { "Not ready" };
            let until = text(&st["trusted_until"]);
            rows.push(v_flex().px_4().py_3().gap_1p5()
                .child(kv("Apple's terms", if agreed.is_empty() { "Not agreed".into() } else { format!("Agreed {agreed}") }, &text(&v["terms"]["text"]), cx))
                .child(kv("Downloads", word, if downloads { "" } else { &said }, cx))
                .when(signed, |d| d.child(kv("Next sign-in", if until.is_empty() { "Password and code".into() } else { format!("Password only · No code until {until}") }, "Apple ends the session after about a day; Download Xcode signs in again", cx)))
                .child(kv("Signing", if signing { text(&st["signing_line"]) } else { "Not signed in".into() }, "xtool: device builds and installs; its sign-in lasts about a year", cx))
                .children(v["signing_error"].as_str().filter(|e| !signing && !e.is_empty()).map(|e| wrong(format!("xtool: {e}"), cx))).into_any_element());
        }
        rows.extend(self.sign_in(&v, form, window, cx));
        section("Apple Account", top, rows, cx)
    }

    /// Download Xcode: the terms, a sign-in when the download needs one, then the download (and whether to keep the .xip)
    pub(super) fn xcode(&mut self, window: &mut Window, cx: &mut Cx) -> Vec<AnyElement> {
        // a fresh answer from Apple: is the session still good for downloads
        if self.pick_of("asked").is_empty() {
            self.chosen.insert("asked".into(), "1".into());
            self.account("check", json!({}), window, cx);
        }
        let v = self.val(PATH);
        let st = &v["status"];
        let checking = v["checking"] == true || self.sending("/api/hub/account/check");
        let running = v["run"].is_object() && v["run"]["done"].is_null();
        let agreed = !text(&v["terms"]["accepted"]).is_empty();
        let sound = !st.is_null() && st["error"].is_null();
        let (signed, expired, downloads) = (sound && st["signed_in"] == true, sound && (st["session_ok"] == false || st["expired"] == true), sound && st["downloads"] == "ok");
        let ready = agreed && signed && downloads && !running;
        let form = agreed && !st.is_null() && !checking && !running && (!signed || expired || (!downloads && self.is("acct-form")));
        let mut body = vec![];
        if let Some(e) = st["error"].as_str() {
            body.push(h_flex().gap_2().child(div().flex_1().child(wrong(e.to_string(), cx))).child(self.check("xc-check", checking, cx)).into_any_element());
        }
        if agreed && (st.is_null() || (checking && !running && !signed)) {
            body.push(muted("Checking the Apple Account…", cx).into_any_element());
        } else if signed && !running {
            body.push(v_flex().gap_1p5().child(kv("Apple Account", text(&st["apple_id"]), "", cx)).child(kv("Downloads", if downloads { "Ready" } else if expired { "Sign in again" } else { "Not ready" }, "", cx)).into_any_element());
            if !downloads && !expired {
                let why = text(&st["downloads"]);
                body.push(h_flex().gap_2().child(div().flex_1().child(wrong(if why.is_empty() { "Downloads are not ready".into() } else { why }, cx))).child(self.check("xc-check2", checking, cx))
                    .when(!self.is("acct-form"), |d| d.child(Button::new("xc-again").small().outline().label("Sign in again").on_click(cx.listener(|p, _, _, cx| p.set("acct-form", true, cx))))).into_any_element());
            }
        }
        body.extend(self.sign_in(&v, form, window, cx));
        let keep = self.pick_of("xip-drop").is_empty();
        body.push(row("Keep the .xip", "In your download folder, for the next SDK build without downloading again", Switch::new("xip-keep").small().checked(keep).on_click(cx.listener(|p, on: &bool, _, cx| p.set("xip-drop", !*on, cx)))).into_any_element());
        body.push(h_flex().justify_end().gap_2().child(Button::new("xc-no").small().outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
            .child(main("xc-go", "download", "Download").disabled(!ready).on_click(cx.listener(move |p, _, window, cx| p.send("/api/hub/develop/start", json!({"kind": "xcode", "keep_xip": keep}), window, cx, |_, _, window, cx| { window.close_dialog(cx); toast("Setup started: xcode", window, cx) })))).into_any_element());
        body
    }
}
