// What the app needs of the browser: files saved and picked, the speakers and the microphone
export const stamp = () => new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-");
export function saveUrl(url, name) {
  const a = document.createElement("a");
  a.href = url; a.download = name; document.body.append(a); a.click(); a.remove();
}
export function saveBytes(name, b) {
  const u = URL.createObjectURL(new Blob([b]));
  saveUrl(u, name);
  setTimeout(() => URL.revokeObjectURL(u), 10000);
}
// Asks for an app file and posts it; the hub's answer as text, null when nothing was picked
export function pickAndSend(url) {
  return new Promise((done, fail) => {
    const i = document.createElement("input");
    i.type = "file"; i.accept = ".ipa,.zip";
    i.oncancel = () => done(null);
    i.onchange = async () => {
      const f = i.files[0];
      if (!f) return done(null);
      try {
        const r = await fetch(`${url}${url.includes("?") ? "&" : "?"}name=${encodeURIComponent(f.name)}`, { method: "POST", headers: { "X-X86sim": "1" }, body: f }), t = await r.text();
        if (r.ok) done(t); else { let m = r.statusText; try { m = JSON.parse(t).error || m; } catch {} fail(m); }
      } catch (e) { fail(String(e.message || e)); }
    };
    i.click();
  });
}
export const newWindow = (hash) => window.open(location.pathname + location.search + hash, "_blank", "popup,width=480,height=880");
const canOpus = "AudioDecoder" in window && window.isSecureContext;
export const audioCodec = () => (canOpus ? "opus" : "pcm");
// The device's sound, 10 ms packets scheduled ~30 ms ahead; the microphone as 16-bit mono 48 kHz frames
export class Audio {
  constructor() { this.canMic = !!navigator.mediaDevices?.getUserMedia && window.isSecureContext && "AudioWorkletNode" in window; }
  play(on) {
    if (this.dec && this.dec.state !== "closed") this.dec.close();
    this.dec = null;
    this.ctx?.close().catch(() => {});
    this.ctx = null;
    if (!on) return false;
    this.ctx = new AudioContext({ sampleRate: 48000, latencyHint: "interactive" });
    this.ctx.resume();
    this.gain = this.ctx.createGain();
    this.gain.connect(this.ctx.destination);
    this.next = 0; this.min = 1; this.n = 0;
    if (canOpus) {
      this.dec = new AudioDecoder({ output: (d) => { const p = []; for (let c = 0; c < Math.min(2, d.numberOfChannels); c++) { const a = new Float32Array(d.numberOfFrames); d.copyTo(a, { planeIndex: c, format: "f32-planar" }); p.push(a); } this.put(p, d.numberOfFrames); d.close(); }, error: () => { this.dec = null; } });
      this.dec.configure({ codec: "opus", sampleRate: 48000, numberOfChannels: 2 });
    }
    return true;
  }
  packet(kind, b, volume) {
    if (!this.ctx) return;
    this.gain.gain.value = volume;
    if (kind === 3) { this.t = (this.t || 0) + 10000; if (this.dec?.state === "configured") this.dec.decode(new EncodedAudioChunk({ type: "key", timestamp: this.t, data: b })); return; }
    const n = b.byteLength / 4, v = new DataView(b.buffer, b.byteOffset, b.byteLength), l = new Float32Array(n), r = new Float32Array(n);
    for (let i = 0; i < n; i++) { l[i] = v.getInt16(i * 4, true) / 32768; r[i] = v.getInt16(i * 4 + 2, true) / 32768; }
    this.put([l, r], n);
  }
  put(p, n) {
    const c = this.ctx;
    if (!c) return;
    const now = c.currentTime;
    if (this.next < now + 0.005) { this.next = now + 0.03; this.min = 1; this.n = 0; } else if (this.next > now + 0.15) return;
    // what piled up for a second is dropped again, a packet at a time
    this.min = Math.min(this.min, this.next - now);
    if (++this.n >= 100) { const skip = this.min > 0.045; this.min = 1; this.n = 0; if (skip) return; }
    const b = c.createBuffer(2, n, 48000), s = c.createBufferSource();
    b.copyToChannel(p[0], 0); b.copyToChannel(p[1] || p[0], 1);
    s.buffer = b; s.connect(this.gain); s.start(this.next);
    this.next += n / 48000;
  }
  record(on, to) {
    if (this.mic) { this.mic.stream.getTracks().forEach((t) => t.stop()); this.mic.ctx.close().catch(() => {}); this.mic = null; }
    if (!on || !this.canMic) return false;
    (async () => {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
      const ctx = new AudioContext({ latencyHint: "interactive" });
      this.mic = { stream, ctx };
      await ctx.audioWorklet.addModule("mic.js");
      const node = new AudioWorkletNode(ctx, "x86sim-mic", { numberOfInputs: 1, numberOfOutputs: 0, channelCount: 1, channelCountMode: "explicit" });
      node.port.onmessage = (e) => { const f = e.data, o = new DataView(new ArrayBuffer(f.length * 2)); for (let i = 0; i < f.length; i++) o.setInt16(i * 2, Math.max(-32768, Math.min(32767, Math.round(f[i] * 32767))), true); to(new Uint8Array(o.buffer)); };
      ctx.createMediaStreamSource(stream).connect(node);
    })().catch(() => {});
    return true;
  }
}
