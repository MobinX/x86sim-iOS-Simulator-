// The device's picture in the browser: a canvas of its own under the app's (which is transparent there), so a decoded
// frame goes straight to the GPU. Also the fingers on it: the app's toolkit makes taps and scrolls of touches, a device
// wants the touches themselves.
export class Video {
  constructor(onSize, onSay, onTouch) {
    Object.assign(this, { onSize, onSay, onTouch, dec: null, codec: "", needKey: true, w: 0, h: 0, n: 0, late: 0, live: false, pts: new Map(), mode: null });
    const c = (this.canvas = document.createElement("canvas"));
    c.style.cssText = "position:fixed;z-index:-1;display:none";
    document.body.prepend(c);
    this.ctx = c.getContext("2d", { alpha: false, desynchronized: !location.search.includes("nodesync") });
    this.can3d = !!window.Duo3D?.supported();
    this.off = new AbortController();
    for (const t of ["pointerdown", "pointermove", "pointerup", "pointercancel", "wheel"]) document.addEventListener(t, this.to3d, { capture: true, passive: false, signal: this.off.signal });
    for (const [t, f] of Object.entries({ pointerdown: this.down, pointermove: this.move, pointerup: this.up, pointercancel: this.up })) document.addEventListener(t, f, { capture: true, passive: false, signal: this.off.signal });
    window.__x86simVideo ??= this;
  }
  place(x, y, w, h, r, live) {
    const s = this.canvas.style;
    s.display = w > 0 ? "block" : "none"; s.left = x + "px"; s.top = y + "px"; s.width = w + "px"; s.height = h + "px"; s.borderRadius = r + "px";
    this.live = live;
  }
  // ---- a two-screen phone in 3D (duo3d.js, with Apple's own model): it takes the picture's place, over the whole room
  async start3d(control) {
    if (this.duo || this.asked3d) return;
    this.asked3d = true;
    const model = await window.Duo3D.load();
    if (!this.asked3d) return;
    const flat = () => { this.end3d(); this.can3d = false; this.onSay("flat"); };
    this.duo = model && window.Duo3D.create({ model, control, a11y: null, send: (x) => this.onTouch(JSON.stringify(x)), onFrame: (w, h, s) => { this.n++; if (s === "inner" || !this.shown) { this.shown = true; this.onSize(w, h); } }, onNoH264: flat, onLost: flat });
    if (!this.duo) return flat();
    // the keys stay the app's
    this.duo.canvas.focus = () => {};
    this.duo.el.style.cssText += ";position:fixed;z-index:-1";
    document.body.prepend(this.duo.el);
    this.canvas.style.display = "none";
    if (this.said) this.duo.state(this.said);
    if (this.room) this.place3d(...this.room);
    this.onSay("key-frame"); this.onTouch('{"t":"key-frame","s":"outer"}');
  }
  end3d() { this.asked3d = false; if (this.duo) { this.duo.close(); this.duo.el.remove(); this.duo = null; } }
  place3d(x, y, w, h, live) {
    const same = this.room && this.room[2] === w && this.room[3] === h && this.fitted;
    this.room = [x, y, w, h, live]; this.live = live;
    if (!this.duo) return;
    this.canvas.style.display = "none";
    const s = this.duo.el.style; s.left = x + "px"; s.top = y + "px"; s.width = w + "px"; s.height = h + "px";
    if (!same) { this.duo.resize(w, h); this.fitted = true; }
  }
  // the pointer over the room is the phone's (it turns, folds and touches it); the app hears of it too, for the keys
  to3d = (e) => {
    const d = this.duo;
    if (!d || e.target === d.canvas || !this.room) return;
    const [x, y, w, h, live] = this.room;
    if (!live || e.clientX < x || e.clientX > x + w || e.clientY < y || e.clientY > y + h) return;
    if (e.type === "wheel") { e.preventDefault(); e.stopPropagation(); }
    d.canvas.dispatchEvent(e.type === "wheel" ? new WheelEvent("wheel", e) : new PointerEvent(e.type, e));
  };
  state(json) { this.said = JSON.parse(json); this.duo?.state(this.said); }
  hinge(deg) { this.duo?.command(deg); }
  pose(deg, orientation) { this.duo?.pose(deg, orientation || undefined); }
  resetView() { this.duo?.resetView(); }
  ground(css) { document.body.style.background = css; }
  draw(f, w, h) {
    const c = this.canvas, d = devicePixelRatio || 1, room = Math.round(parseFloat(c.style.width) * d) || w, cw = Math.min(w, room), ch = Math.round((h * cw) / w);
    if (c.width !== cw || c.height !== ch) { c.width = cw; c.height = ch; this.ctx.imageSmoothingQuality = "high"; }
    this.ctx.drawImage(f, 0, 0, cw, ch);
    this.n++;
    if (w !== this.w || h !== this.h || !this.shown) { this.w = w; this.h = h; this.shown = true; this.onSize(w, h); }
  }
  packet(buf) {
    const v = new DataView(buf), kind = v.getUint8(0), key = v.getUint8(1) === 1, w = v.getUint16(2, true), h = v.getUint16(4, true), t = Number(v.getBigUint64(6, true)), data = new Uint8Array(buf, 14);
    if (this.asked3d && (kind & 15) <= 2) { this.duo?.packet(kind, key, w, h, t, data); return; }
    this.age = Date.now() - t / 1000;
    if (kind === 6) {
      this.late = this.age > 250 ? this.late + 1 : 0;
      if (this.late > 60) { this.late = 0; return this.onSay("slow"); }
      const f = new VideoFrame(data, { format: "BGRX", codedWidth: w, codedHeight: h, timestamp: t });
      this.draw(f, w, h); f.close();
    } else if (kind === 1) this.h264(key, w, h, t, data);
    else if (kind === 2) createImageBitmap(new Blob([data], { type: "image/jpeg" })).then((b) => { this.draw(b, b.width, b.height); b.close(); }).catch(() => {});
  }
  h264(key, w, h, t, data) {
    if (this.needKey && !key) return;
    if (key) {
      const i = data.findIndex((b, i) => b === 0 && data[i + 1] === 0 && data[i + 2] === 1 && (data[i + 3] & 31) === 7), x = (o) => data[i + o].toString(16).padStart(2, "0");
      const codec = i < 0 ? this.codec : "avc1." + x(4) + x(5) + x(6);
      if (!this.dec || this.dec.state === "closed") {
        this.codec = "";
        this.dec = new VideoDecoder({ output: (f) => { this.draw(f, f.displayWidth, f.displayHeight); f.close(); }, error: () => { this.needKey = true; this.onSay("key-frame"); } });
      }
      if (codec !== this.codec) { this.dec.configure({ codec, optimizeForLatency: true, codedWidth: w, codedHeight: h }); this.codec = codec; }
      this.needKey = false;
    }
    if (this.dec.decodeQueueSize > 4 && !key) { this.needKey = true; return this.onSay("key-frame"); }
    this.dec.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp: t, data }));
  }
  reset() { this.needKey = true; this.duo?.reset(); this.shown = false; if (this.dec && this.dec.state !== "closed") this.dec.close(); this.dec = null; }
  // ---- fingers: one is a touch (after 60 ms, in case a second follows), two are Apple's two-finger gesture
  at(e) { const r = this.canvas.getBoundingClientRect(); return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))]; }
  one(p, a) { this.onTouch(JSON.stringify({ t: "touch", p, x: a[0], y: a[1] })); }
  two(p) { const [a, b] = [...this.pts.values()]; this.onTouch(JSON.stringify({ t: "touch2", p, x1: a[0], y1: a[1], x2: b[0], y2: b[1] })); }
  first = () => { if (this.mode !== "wait") return; this.mode = "one"; this.one("down", this.start); const [p] = this.pts.values(); if (p[0] !== this.start[0] || p[1] !== this.start[1]) this.one("move", p); };
  mine(e) { if (this.duo) return false; if (e.pointerType !== "touch" && e.pointerType !== "pen") return false; if (this.pts.has(e.pointerId)) return true; if (e.type !== "pointerdown" || !this.live) return false; const r = this.canvas.getBoundingClientRect(); return e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom; }
  down = (e) => {
    if (!this.mine(e)) return;
    e.preventDefault(); e.stopPropagation();
    const p = this.at(e); this.pts.set(e.pointerId, p);
    if (this.pts.size === 1) { this.mode = "wait"; this.start = p; this.timer = setTimeout(this.first, 60); }
    else if (this.pts.size === 2 && this.mode === "wait") { clearTimeout(this.timer); this.mode = "two"; this.two("down"); }
    else if (this.pts.size === 2 && this.mode === "one") { this.one("up", [...this.pts.values()][0]); this.mode = "two"; this.two("down"); }
  };
  move = (e) => {
    if (!this.pts.has(e.pointerId)) return;
    e.preventDefault(); e.stopPropagation(); this.pts.set(e.pointerId, this.at(e));
    if (this.mode === "one") this.one("move", this.at(e)); else if (this.mode === "two" && this.pts.size === 2) this.two("move");
  };
  up = (e) => {
    if (!this.pts.has(e.pointerId)) return;
    e.preventDefault(); e.stopPropagation(); this.pts.set(e.pointerId, this.at(e));
    if (this.mode === "wait") { clearTimeout(this.timer); this.first(); }
    if (this.mode === "one") this.one("up", this.at(e)); else if (this.mode === "two" && this.pts.size === 2) this.two("up");
    this.pts.delete(e.pointerId); this.mode = this.pts.size === 0 ? null : "lifted";
  };
  record(on, name) {
    if (!on) { this.name = name; this.rec?.stop(); this.rec = null; return true; }
    const type = ["video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm"].find((t) => window.MediaRecorder && MediaRecorder.isTypeSupported(t));
    if (!type) return false;
    const parts = [], rec = (this.rec = new MediaRecorder(this.canvas.captureStream(60), { mimeType: type, videoBitsPerSecond: 8e6 }));
    rec.ondataavailable = (e) => e.data.size && parts.push(e.data);
    rec.onstop = () => { const u = URL.createObjectURL(new Blob(parts, { type: "video/webm" })), a = document.createElement("a"); a.href = u; a.download = this.name; a.click(); setTimeout(() => URL.revokeObjectURL(u), 10000); };
    rec.start(1000);
    return true;
  }
  close() { this.off.abort(); this.end3d(); this.reset(); this.canvas.remove(); }
}
