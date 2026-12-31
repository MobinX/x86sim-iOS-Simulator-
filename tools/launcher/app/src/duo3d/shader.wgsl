// The skinned model, its UsdPreviewSurface materials (base colour, metallic, roughness, occlusion, a normal map, opacity,
// clearcoat) lit by a photo studio around the camera, as ../web/js/duo3d.js draws it
struct Frame {
    rot: mat3x3f,
    centre: vec4f,
    // x and y scale of the projected point, x and y offset
    fit: vec4f,
    // the camera's distance, near, far
    depth: vec4f,
    // the shadow on the floor: middle, half its width and height, in pixels of the picture
    shadow: vec4f,
    ground: vec4f,
    bones: array<mat4x4f, 32>,
}
struct Mat {
    // for base, metallic, roughness, occlusion, normal, opacity: is there a texture, its uv set, its channel
    tex: array<vec4f, 6>,
    nscale: vec4f,
    nbias: vec4f,
    base: vec4f,
    // metallic, roughness, opacity, clearcoat
    mat: vec4f,
    // clearcoat roughness, whether it is a screen, how far it is lifted
    coat: vec4f,
}
@group(0) @binding(0) var<uniform> f: Frame;
@group(1) @binding(0) var<uniform> m: Mat;
@group(1) @binding(1) var smp: sampler;
@group(1) @binding(2) var t0: texture_2d<f32>;
@group(1) @binding(3) var t1: texture_2d<f32>;
@group(1) @binding(4) var t2: texture_2d<f32>;
@group(1) @binding(5) var t3: texture_2d<f32>;
@group(1) @binding(6) var t4: texture_2d<f32>;
@group(1) @binding(7) var t5: texture_2d<f32>;
@group(2) @binding(0) var pic: texture_2d<f32>;
@group(2) @binding(1) var edge: sampler;

struct V {
    @builtin(position) pos: vec4f,
    @location(0) n: vec3f,
    @location(1) p: vec3f,
    @location(2) uv: vec2f,
    @location(3) uv1: vec2f,
}

@vertex
fn vs(@location(0) p: vec3f, @location(1) n: vec4f, @location(2) uv: vec2f, @location(3) uv1: vec2f, @location(4) j: vec4u, @location(5) w: vec4f) -> V {
    let sk = f.bones[j.x] * w.x + f.bones[j.y] * w.y + f.bones[j.z] * w.z + f.bones[j.w] * w.w;
    var q = f.rot * (sk * vec4f(p, 1.0)).xyz - f.centre.xyz;
    // a screen lies on a black panel in the same plane: half a pixel nearer, so the panel never shows through
    q.z += m.coat.z;
    let d = f.depth.x - q.z;
    // depth as a perspective projection's, which interpolates exactly across a triangle
    let near = f.depth.y;
    let far = f.depth.z;
    var o: V;
    o.pos = vec4f(q.x * f.depth.x * f.fit.x + f.fit.z * d, q.y * f.depth.x * f.fit.y + f.fit.w * d, far * (d - near) / (far - near), d);
    o.n = f.rot * (mat3x3f(sk[0].xyz, sk[1].xyz, sk[2].xyz) * n.xyz);
    o.p = q;
    o.uv = uv;
    o.uv1 = uv1;
    return o;
}

fn box(x: f32, a: f32, b: f32, soft: f32) -> f32 {
    return smoothstep(a - soft, a + soft, x) * (1.0 - smoothstep(b - soft, b + soft, x));
}
// a dark floor, a softbox overhead, a strip light at each side, a faint card behind the camera; the lights spread and dim
// as the surface gets rougher (r 0 sharp, 1 diffuse)
fn studio(d: vec3f, r: f32) -> vec3f {
    let s = r * r;
    let k = 1.0 / (1.0 + 5.0 * s);
    let e = 0.9 * s;
    var c = mix(vec3f(0.008, 0.008, 0.009), vec3f(0.07, 0.071, 0.075), smoothstep(0.2 - e, 0.9 + e, d.y * 0.5 + 0.5));
    c += vec3f(2.0) * k * smoothstep(0.6 - e, 0.8 + e * 0.5, d.y) * box(d.x, -0.55, 0.55, 0.12 + e) * box(d.z, -0.2, 0.9, 0.15 + e);
    c += vec3f(1.05, 1.03, 1.0) * k * smoothstep(0.78 - e, 0.9 + e * 0.2, -d.x) * box(d.y, -0.3, 0.65, 0.12 + e);
    c += vec3f(0.38, 0.40, 0.45) * k * smoothstep(0.8 - e, 0.92 + e * 0.2, d.x) * box(d.y, -0.2, 0.6, 0.15 + e);
    c += vec3f(0.05) * smoothstep(0.8 - e, 0.97, d.z);
    return c + vec3f(0.12) * s;
}
fn lin(g: vec3f) -> vec3f { return pow(max(g, vec3f(0.0)), vec3f(2.2)); }
fn srgb(l: vec3f) -> vec3f { return pow(clamp(l, vec3f(0.0), vec3f(1.0)), vec3f(1.0 / 2.2)); }
fn tone(c: vec3f) -> vec3f { return c * (2.51 * c + 0.03) / (c * (2.43 * c + 0.59) + 0.14); }
fn at(v: V, i: i32) -> vec2f {
    let uv = select(v.uv, v.uv1, m.tex[i].y > 0.5);
    return vec2f(uv.x, 1.0 - uv.y);
}
fn channel(t: vec4f, i: i32) -> f32 { return t[u32(m.tex[i].z)]; }

@fragment
fn fs(v: V) -> @location(0) vec4f {
    let look = normalize(vec3f(0.0, 0.0, f.depth.x) - v.p);
    var n = normalize(v.n);
    n = select(n, -n, dot(n, look) < 0.0);
    // (every texture is read here: a branch may not hold one)
    let shown = textureSample(pic, edge, vec2f(v.uv.x, 1.0 - v.uv.y)).rgb;
    let c0 = textureSample(t0, smp, at(v, 0));
    let c1 = textureSample(t1, smp, at(v, 1));
    let c2 = textureSample(t2, smp, at(v, 2));
    let c3 = textureSample(t3, smp, at(v, 3));
    let c4 = textureSample(t4, smp, at(v, 4));
    let c5 = textureSample(t5, smp, at(v, 5));
    let uv = select(v.uv, v.uv1, m.tex[4].y > 0.5);
    let dx = dpdx(v.p);
    let dy = -dpdy(v.p);
    let ux = dpdx(uv);
    let uy = -dpdy(uv);
    if (m.coat.y > 0.5) {
        // a screen: its picture as emitted light under cover glass
        let fr = pow(1.0 - max(dot(n, look), 0.0), 5.0);
        return vec4f(srgb(lin(shown) + studio(reflect(-look, n), 0.0) * (0.04 + 0.96 * fr) * 0.3), 1.0);
    }
    if (m.tex[4].x > 0.5) {
        // the normal map, in a tangent frame from the uv set's derivatives
        let p2 = cross(dy, n);
        let p1 = cross(n, dx);
        let t = p2 * ux.x + p1 * uy.x;
        let b = p2 * ux.y + p1 * uy.y;
        let k = max(dot(t, t), dot(b, b));
        if (k > 1e-20) {
            let q = inverseSqrt(k);
            n = normalize(mat3x3f(t * q, b * q, n) * (c4.rgb * m.nscale.xyz + m.nbias.xyz));
        }
    }
    let base = m.base.rgb * select(vec3f(1.0), lin(c0.rgb), m.tex[0].x > 0.5);
    let metal = select(m.mat.x, channel(c1, 1), m.tex[1].x > 0.5);
    let rough = clamp(select(m.mat.y, channel(c2, 2), m.tex[2].x > 0.5), 0.02, 1.0);
    let occ = select(1.0, channel(c3, 3), m.tex[3].x > 0.5);
    let a = clamp(select(m.mat.z, channel(c5, 5), m.tex[5].x > 0.5), 0.0, 1.0);
    let r = reflect(-look, n);
    let fr = pow(1.0 - max(dot(n, look), 0.0), 5.0);
    let f0 = mix(vec3f(0.04), base, metal);
    let fres = f0 + (max(vec3f(1.0 - rough), f0) - f0) * fr;
    var col = (base * (1.0 - metal) * studio(n, 1.0) * 1.6 + fres * studio(r, rough)) * mix(0.35, 1.0, occ);
    // the clear coat: a second, smooth reflection over it
    let fc = (0.04 + 0.96 * fr) * m.mat.w;
    let coat = studio(r, m.coat.x) * fc;
    col = col * (1.0 - fc) + coat;
    // premultiplied: a see-through surface still shows its reflections
    return vec4f(srgb(tone(col * a + coat * (1.0 - a))), clamp(a + fc * 0.5, 0.0, 1.0));
}

// the ground with the phone's shadow on it
@vertex
fn floor_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 1.0, 1.0);
}
@fragment
fn floor_fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let d = length((p.xy - f.shadow.xy) / max(f.shadow.zw, vec2f(1.0)));
    let dark = select(mix(0.42, 0.18, d / 0.55), mix(0.18, 0.0, (d - 0.55) / 0.45), d > 0.55);
    return vec4f(f.ground.rgb * (1.0 - select(0.0, dark, d < 1.0)), 1.0);
}
