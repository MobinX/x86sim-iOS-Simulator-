import "./duo3d.js"; import init from "./app.js"; init().catch((e) => { if (!String(e).includes("control flow")) { document.body.textContent = "x86Sim needs WebGL 2 or WebGPU: " + e; } });
