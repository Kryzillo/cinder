//! The scene on Direct3D 12 (Windows), drawn with the wgpu device eframe's window already has: two off-screen
//! pictures the size the level asks for, each pass reading the one and writing the other.

use super::{Line, Scene, say};
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The same scene as the OpenGL version's, kept in step with it: one triangle over the picture, and for every
/// pixel `steps` rounds of folding and turning a point, coloured by where it went and blended with the last
/// pass's picture.
const SHADER: &str = "
struct Params {
    res: vec2<f32>,
    time: f32,
    steps: u32,
}
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var prev: texture_2d<f32>;
@group(0) @binding(2) var prev_sampler: sampler;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    var p = (at.xy * 2.0 - params.res) / params.res.y * 1.5;
    let t = params.time * 0.2;
    var col = vec3<f32>(0.0);
    var weight = 0.3;
    for (var i = 0u; i < params.steps; i++) {
        let fi = f32(i);
        p = abs(p) / max(dot(p, p), 0.02) - vec2<f32>(0.9 + 0.1 * sin(t), 0.6 + 0.1 * cos(t * 1.3));
        let a = t + fi * 0.37;
        let c = cos(a);
        let s = sin(a);
        p = vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
        col += (0.5 + 0.5 * cos(vec3<f32>(0.0, 2.1, 4.2) + length(p) * 2.0 + fi * 0.25)) * exp(-0.3 * dot(p, p)) * weight;
        weight *= 0.75;
    }
    let old = textureSampleLevel(prev, prev_sampler, at.xy / params.res + 0.002 * vec2<f32>(cos(t * 5.0), sin(t * 5.0)), 0.0).rgb;
    return vec4<f32>(mix(col, old, 0.5), 1.0);
}";

/// The window's graphics setup: Direct3D 12, on the card Cinder shows (`card`: PCI vendor and device ids).
pub fn options(card: Option<(u32, u32)>, allow_software: bool) -> WgpuConfiguration {
    let mut setup = WgpuSetupCreateNew::without_display_handle(); // eframe fills in the display
    setup.instance_descriptor.backends = wgpu::Backends::DX12;
    setup.native_adapter_selector = Some(Arc::new(move |adapters: &[wgpu::Adapter], _surface: Option<&wgpu::Surface<'_>>| {
        let found: Vec<(u32, u32, bool)> = adapters.iter().map(|a| a.get_info()).map(|i| (i.vendor, i.device, i.device_type == wgpu::DeviceType::Cpu)).collect();
        super::pick_adapter(&found, card, allow_software).map(|i| adapters[i].clone())
    }));
    WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() }
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    scene: Scene,
    pipeline: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    /// The two pictures, and for each the bindings that read it; `at` is the one drawn last.
    pictures: [wgpu::TextureView; 2],
    reads: [wgpu::BindGroup; 2],
    at: usize,
    /// The last work handed to the card, until it's known to be done.
    pending: Option<wgpu::SubmissionIndex>,
    /// Set by the driver when it takes the device away, in its words.
    lost: Arc<Mutex<Option<String>>>,
}

impl Renderer {
    /// Builds the scene, and names the adapter that will draw it ("AMD Radeon RX 7900 XTX (Direct3D 12)").
    pub fn new(cc: &eframe::CreationContext<'_>, scene: Scene) -> Result<(Self, String), String> {
        let state = cc.wgpu_render_state.as_ref().ok_or("The test window has no Direct3D to draw with.")?;
        let (device, queue) = (state.device.clone(), state.queue.clone());
        let info = state.adapter.get_info();
        let name = format!("{} ({})", info.name, if info.backend == wgpu::Backend::Dx12 { "Direct3D 12".into() } else { format!("{:?}", info.backend) });
        let lost = Arc::new(Mutex::new(None));
        let seen = lost.clone();
        device.set_device_lost_callback(move |reason, message| *seen.lock().unwrap() = Some(format!("Direct3D reported that its device was lost ({reason:?}): {}", message.trim())));
        // a scene the driver can't take (too large a picture for it, out of memory) is said plainly, not left to crash
        device.on_uncaptured_error(Arc::new(|error: wgpu::Error| {
            say(Line::Fatal(format!("The graphics driver couldn't set up or draw the test's scene: {}.", error.to_string().trim().trim_end_matches('.'))));
            std::process::exit(1);
        }));

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("cinder stress scene"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                entry(1, wgpu::BindingType::Texture { multisampled: false, sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2 }),
                entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cinder stress scene"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())] }),
            multiview_mask: None,
            cache: None,
        });
        // res, time, steps: 16 bytes
        let params = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let pictures = [0, 1].map(|_| {
            let picture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("cinder stress picture"),
                size: wgpu::Extent3d { width: scene.w, height: scene.h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                // the format egui shows as a picture
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            picture.create_view(&wgpu::TextureViewDescriptor::default())
        });
        let reads = [0, 1].map(|i: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&pictures[i]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
                ],
            })
        });
        Ok((Renderer { device, queue, scene, pipeline, params, pictures, reads, at: 0, pending: None, lost }, name))
    }

    /// Hands the card `passes` redraws of the scene without waiting for them: as one piece, or with `strips` above
    /// one, each pass as that many pieces.
    pub fn queue(&mut self, passes: u32, strips: u32, time: f32) {
        let Scene { w, h, steps, .. } = self.scene;
        let params = [(w as f32).to_le_bytes(), (h as f32).to_le_bytes(), time.to_le_bytes(), steps.to_le_bytes()].concat();
        self.queue.write_buffer(&self.params, 0, &params);
        let mut encoder = None;
        for _ in 0..passes {
            let to = 1 - self.at;
            for s in 0..strips {
                let piece = encoder.get_or_insert_with(|| self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()));
                let mut pass = piece.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.pictures[to],
                        depth_slice: None,
                        resolve_target: None,
                        // the strips cover every pixel between them, so there's nothing to clear first
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.reads[self.at], &[]);
                let (y0, y1) = (h * s / strips, h * (s + 1) / strips);
                pass.set_scissor_rect(0, y0, w, y1 - y0);
                pass.draw(0..3, 0..1);
                drop(pass);
                // a pass that's cut up goes to the card strip by strip, so other programs' drawing fits between
                if strips > 1 {
                    self.pending = encoder.take().map(|piece| self.queue.submit([piece.finish()]));
                }
            }
            self.at = to;
        }
        if let Some(piece) = encoder {
            self.pending = Some(self.queue.submit([piece.finish()]));
        }
    }

    /// Waits until everything queued has been drawn. Err when the driver took the device away, as it put it.
    pub fn wait(&mut self) -> Result<(), String> {
        while let Some(index) = self.pending.clone() {
            // in one-second steps, so a lost device is noticed even if its work is never reported done
            let waited = self.device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(Duration::from_secs(1)) });
            if let Some(why) = self.lost.lock().unwrap().take() {
                return Err(why);
            }
            match waited {
                Ok(_) => self.pending = None,
                Err(wgpu::PollError::Timeout) => {}
                Err(e) => return Err(format!("Direct3D couldn't say whether the drawing was done: {e}")),
            }
        }
        match self.lost.lock().unwrap().take() {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    /// The picture, for the window to show.
    pub fn picture(&self, frame: &mut eframe::Frame) -> egui::TextureId {
        let state = frame.wgpu_render_state().expect("the window draws with wgpu");
        state.renderer.write().register_native_texture(&state.device, &self.pictures[0], wgpu::FilterMode::Linear)
    }
}
