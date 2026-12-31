//! Draws the model with wgpu on a thread of its own, into a picture the window then shows
use super::{Mat, Model, Tex, V3, VERT};
use std::sync::{Arc, mpsc};
use wgpu::util::{BufferInitDescriptor, DeviceExt};

/// A screen's picture: its size, BGRX
pub type Pic = (u32, u32, Vec<u8>);

/// One picture to draw (duo3d.rs `Duo::draw`)
pub struct Job {
    pub size: [u32; 2],
    pub ground: [f32; 3],
    pub shadow: [f32; 4],
    pub rot: [V3; 3],
    pub centre: V3,
    pub fit: [f32; 4],
    pub depth: V3,
    pub bones: Vec<f32>,
    pub pics: [Option<Pic>; 2],
}

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const BONES: usize = 32;
const SAMPLES: u32 = 4;

pub fn start(model: Arc<Model>, drawn: impl Fn(Option<Pic>) + Send + 'static) -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::spawn(move || {
        let mut gpu = match Gpu::new(&model) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("x86sim: the iPhone Duo in 3D: {e}");
                return drawn(None);
            }
        };
        for j in rx {
            let size = j.size;
            drawn(gpu.draw(&model, j).map(|b| (size[0], size[1], b)));
        }
    });
    tx
}

/// What pictures of one size are drawn into
struct Target {
    size: [u32; 2],
    color: wgpu::Texture,
    many: wgpu::TextureView,
    depth: wgpu::TextureView,
    back: wgpu::Buffer,
    row: u32,
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    floor: wgpu::RenderPipeline,
    solid: wgpu::RenderPipeline,
    clear: wgpu::RenderPipeline,
    frame: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    /// a group of the model: its material, whether it is the outer screen
    groups: Vec<wgpu::BindGroup>,
    verts: wgpu::Buffer,
    idx: wgpu::Buffer,
    pic_layout: wgpu::BindGroupLayout,
    edge: wgpu::Sampler,
    pics: [wgpu::BindGroup; 2],
    target: Option<Target>,
}

/// A picture and its halves down to a pixel, four bytes each
fn halves(w: u32, h: u32, px: &[u8]) -> Vec<(u32, u32, Vec<u8>)> {
    let mut out: Vec<(u32, u32, Vec<u8>)> = vec![];
    let (mut w, mut h) = (w, h);
    while w > 1 || h > 1 {
        let from = out.last().map_or(px, |l| &l.2);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut to = Vec::with_capacity((nw * nh * 4) as usize);
        for y in 0..nh {
            let (a, b) = ((y * 2 * w * 4) as usize, ((y * 2 + 1).min(h - 1) * w * 4) as usize);
            for x in 0..nw {
                let (l, r) = ((x * 2 * 4) as usize, ((x * 2 + 1).min(w - 1) * 4) as usize);
                to.extend((0..4).map(|c| ((from[a + l + c] as u16 + from[a + r + c] as u16 + from[b + l + c] as u16 + from[b + r + c] as u16 + 2) / 4) as u8));
            }
        }
        out.push((nw, nh, to));
        (w, h) = (nw, nh);
    }
    out
}

fn texture(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, w: u32, h: u32, px: &[u8]) -> wgpu::TextureView {
    let small = halves(w, h, px);
    let size = |w, h| wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: None, size: size(w, h), mip_level_count: small.len() as u32 + 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[], texture_binding_view_dimension: None,
    });
    for (level, (w, h, px)) in std::iter::once((w, h, px)).chain(small.iter().map(|l| (l.0, l.1, &l.2[..]))).enumerate() {
        let to = wgpu::TexelCopyTextureInfo { texture: &t, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All };
        queue.write_texture(to, px, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None }, size(w, h));
    }
    t.create_view(&Default::default())
}

fn floats<'a>(v: impl IntoIterator<Item = &'a f32>) -> Vec<u8> {
    v.into_iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// A material as the shader has it (`Mat`)
fn uniform(m: &Mat) -> Vec<u8> {
    let slots = [&m.base_tex, &m.metallic_tex, &m.roughness_tex, &m.occlusion_tex, &m.normal_tex, &m.opacity_tex];
    let mut v: Vec<f32> = slots.iter().flat_map(|t| t.as_ref().map_or([0.; 4], |t: &Tex| [1., t.uv as f32, t.channel as f32, 0.])).collect();
    let (scale, bias) = m.normal_tex.as_ref().map_or(([1.; 4], [0.; 4]), |t| (t.scale, t.bias));
    let screen = if m.screen > 0 { 1. } else { 0. };
    v.extend(scale.iter().chain(&bias).chain(&m.base));
    v.extend([0., m.metallic, m.roughness, m.opacity, m.clearcoat, m.clearcoat_roughness, screen, screen * 0.5, 0.]);
    floats(&v)
}

impl Gpu {
    fn new(model: &Model) -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::VULKAN | wgpu::Backends::GL, ..wgpu::InstanceDescriptor::new_without_display_handle() });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })).map_err(|e| e.to_string())?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()), ..Default::default() })).map_err(|e| e.to_string())?;
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let uniform_at = |binding, visibility| wgpu::BindGroupLayoutEntry { binding, visibility, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None };
        let texture_at = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None };
        let sampler_at = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None };
        let layout = |entries: &[wgpu::BindGroupLayoutEntry]| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries });
        let frame_layout = layout(&[uniform_at(0, both)]);
        let mat_layout = layout(&[uniform_at(0, both), sampler_at(1), texture_at(2), texture_at(3), texture_at(4), texture_at(5), texture_at(6), texture_at(7)]);
        let pic_layout = layout(&[texture_at(0), sampler_at(1)]);
        let layouts = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&frame_layout), Some(&mat_layout), Some(&pic_layout)], immediate_size: 0 });
        let floor_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&frame_layout)], immediate_size: 0 });
        use wgpu::VertexFormat::*;
        let attributes = [(Float32x3, 0), (Snorm16x4, 12), (Float32x2, 20), (Float32x2, 28), (Uint8x4, 36), (Unorm8x4, 40)].iter().enumerate().map(|(i, (format, offset))| wgpu::VertexAttribute { format: *format, offset: *offset, shader_location: i as u32 }).collect::<Vec<_>>();
        let model_verts = [Some(wgpu::VertexBufferLayout { array_stride: VERT as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attributes })];
        let pipeline = |vs: &str, fs: &str, blend: Option<wgpu::BlendState>, depth: bool| {
            let floor = vs == "floor_vs";
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(if floor { &floor_layout } else { &layouts }),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers: if floor { &[] } else { &model_verts } },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: Some(depth), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: Default::default() }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: COLOR, blend, write_mask: wgpu::ColorWrites::ALL })] }),
                multiview_mask: None,
                cache: None,
            })
        };
        let (floor, solid) = (pipeline("floor_vs", "floor_fs", None, false), pipeline("vs", "fs", None, true));
        let clear = pipeline("vs", "fs", Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), false);
        let linear = |mode| device.create_sampler(&wgpu::SamplerDescriptor { address_mode_u: mode, address_mode_v: mode, mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, mipmap_filter: wgpu::MipmapFilterMode::Linear, anisotropy_clamp: 8, ..Default::default() });
        let (repeat, edge) = (linear(wgpu::AddressMode::Repeat), linear(wgpu::AddressMode::ClampToEdge));
        let rgba = wgpu::TextureFormat::Rgba8Unorm;
        let images: Vec<wgpu::TextureView> = model.images.iter().map(|b| match image::load_from_memory(b) {
            Ok(i) => { let i = i.into_rgba8(); texture(&device, &queue, rgba, i.width(), i.height(), &i) }
            Err(_) => texture(&device, &queue, rgba, 1, 1, &[255; 4]),
        }).collect();
        let black = texture(&device, &queue, rgba, 1, 1, &[0, 0, 0, 255]);
        let groups = model.head.groups.iter().map(|g| {
            let m = &model.head.mats[g[0]];
            let of = |t: &Option<Tex>| t.as_ref().and_then(|t| images.get(t.image)).unwrap_or(&black).clone();
            let views = [&m.base_tex, &m.metallic_tex, &m.roughness_tex, &m.occlusion_tex, &m.normal_tex, &m.opacity_tex].map(of);
            let buffer = device.create_buffer_init(&BufferInitDescriptor { label: None, contents: &uniform(m), usage: wgpu::BufferUsages::UNIFORM });
            let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&repeat) }];
            entries.extend(views.iter().enumerate().map(|(i, v)| wgpu::BindGroupEntry { binding: i as u32 + 2, resource: wgpu::BindingResource::TextureView(v) }));
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &mat_layout, entries: &entries })
        }).collect();
        let frame = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (32 + BONES as u64 * 16) * 4, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &frame_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() }] });
        let verts = device.create_buffer_init(&BufferInitDescriptor { label: None, contents: &model.verts, usage: wgpu::BufferUsages::VERTEX });
        let indices: Vec<u8> = model.idx.iter().flat_map(|i| i.to_le_bytes()).collect();
        let idx = device.create_buffer_init(&BufferInitDescriptor { label: None, contents: &indices, usage: wgpu::BufferUsages::INDEX });
        let off = || Self::pic_group(&device, &pic_layout, &black, &edge);
        let pics = [off(), off()];
        Ok(Gpu { floor, solid, clear, frame, frame_group, groups, verts, idx, pics, pic_layout, edge, target: None, device, queue })
    }

    fn pic_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, view: &wgpu::TextureView, edge: &wgpu::Sampler) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(edge) }] })
    }

    fn target(&self, size: [u32; 2]) -> Target {
        let make = |format, sample_count, usage| self.device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 }, mip_level_count: 1, sample_count, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[], texture_binding_view_dimension: None,
        });
        let at = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let row = (size[0] * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        Target {
            size,
            color: make(COLOR, 1, at | wgpu::TextureUsages::COPY_SRC),
            many: make(COLOR, SAMPLES, at).create_view(&Default::default()),
            depth: make(DEPTH, SAMPLES, at).create_view(&Default::default()),
            back: self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * size[1]) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false }),
            row,
        }
    }

    fn draw(&mut self, model: &Model, mut j: Job) -> Option<Vec<u8>> {
        for (i, p) in j.pics.iter_mut().enumerate() {
            if let Some((w, h, px)) = p.take().filter(|p| p.0 > 0 && p.1 > 0 && p.2.len() >= (p.0 * p.1 * 4) as usize) {
                let view = texture(&self.device, &self.queue, COLOR, w, h, &px);
                self.pics[i] = Self::pic_group(&self.device, &self.pic_layout, &view, &self.edge);
            }
        }
        if self.target.as_ref().is_none_or(|t| t.size != j.size) {
            self.target = Some(self.target(j.size));
        }
        let t = self.target.as_ref()?;
        // the shader's Frame: each column of the turn is four numbers wide
        let mut v: Vec<f32> = j.rot.iter().chain([&j.centre]).flat_map(|c| [c[0], c[1], c[2], 0.]).collect();
        v.extend(j.fit.iter().chain(&j.depth).chain(&[0.]).chain(&j.shadow).chain(&j.ground).chain(&[1.]));
        v.extend(j.bones.iter().take(BONES * 16));
        self.queue.write_buffer(&self.frame, 0, &floats(&v));
        let mut e = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &t.many, depth_slice: None, resolve_target: Some(&t.color.create_view(&Default::default())), ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Discard } })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &t.depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.), store: wgpu::StoreOp::Discard }), stencil_ops: None }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.frame_group, &[]);
            pass.set_pipeline(&self.floor);
            pass.draw(0..3, 0..1);
            pass.set_vertex_buffer(0, self.verts.slice(..));
            pass.set_index_buffer(self.idx.slice(..), wgpu::IndexFormat::Uint32);
            for (i, (g, mat)) in model.head.groups.iter().zip(&self.groups).enumerate() {
                pass.set_pipeline(if i < model.head.opaque { &self.solid } else { &self.clear });
                pass.set_bind_group(1, mat, &[]);
                pass.set_bind_group(2, &self.pics[(model.head.mats[g[0]].screen == 2) as usize], &[]);
                pass.draw_indexed(g[1] as u32..(g[1] + g[2]) as u32, 0, 0..1);
            }
        }
        let size = t.color.size();
        e.copy_texture_to_buffer(t.color.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &t.back, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(t.row), rows_per_image: None } }, size);
        self.queue.submit([e.finish()]);
        let (tx, rx) = mpsc::channel();
        t.back.map_async(wgpu::MapMode::Read, .., move |r| { let _ = tx.send(r.is_ok()); });
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        if !rx.recv().ok()? {
            return None;
        }
        let wide = t.size[0] as usize * 4;
        let mut out = Vec::with_capacity(wide * t.size[1] as usize);
        t.back.get_mapped_range(..).ok()?.chunks(t.row as usize).for_each(|r| out.extend_from_slice(&r[..wide]));
        t.back.unmap();
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn halves_average() {
        let px = [0, 0, 0, 0, 4, 4, 4, 4, 8, 8, 8, 8, 12, 12, 12, 12];
        let h = super::halves(2, 2, &px);
        assert_eq!(h, vec![(1, 1, vec![6; 4])]);
    }
}
