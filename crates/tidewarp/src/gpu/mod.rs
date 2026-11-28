//! Renders a running preset offscreen with wgpu and reads the image back: the warp pass,
//! the draw list, the blur chain and the display pass. Render passes only, so that the
//! same code can run on WebGL2.

mod draw;
mod mix;
mod noise;
mod sprite;
mod surface;

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

pub(crate) use mix::{Mixer, Picture, Weight};
pub(crate) use sprite::SpriteQuad;
pub(crate) use surface::Surface;

/// Every canvas, blur and output texture has this format, like MilkDrop's 8-bit canvas.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Bytes per vertex of the warp and composite grids: position, uv, rad, ang, hue.
const GRID_STRIDE: u64 = 9 * 4;
/// Bytes per vertex of the draw list: position, color, uv, mode.
const DRAW_STRIDE: u64 = 9 * 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GpuError(pub(crate) String);

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A preset shader in WGSL, as plain data.
#[derive(Debug, Clone)]
pub(crate) struct Program {
    pub(crate) wgsl: String,
    /// The fragment entry point name.
    pub(crate) entry: String,
    /// Binding and size in bytes of the uniform buffer in group 0, if the shader has uniforms.
    pub(crate) uniform: Option<(u32, u32)>,
    pub(crate) textures: Vec<ProgramTexture>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProgramTexture {
    pub(crate) texture_binding: u32,
    pub(crate) sampler_binding: u32,
    pub(crate) source: Source,
    /// Bilinear (true) or point sampling.
    pub(crate) filter: bool,
    /// Wrap (true) or clamp outside 0..1.
    pub(crate) wrap: bool,
    /// 2 or 3 (only the two noisevol textures are 3D).
    pub(crate) dims: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// The canvas: the previous one in the warp shader, the current one in the comp shader.
    Main,
    /// Blur 1 to 3.
    Blur(u8),
    Noise(NoiseTexture),
    /// The `get_fft` levels, one row of `FFT_BINS` texels.
    Spectrum,
    /// A disk texture by name.
    User(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoiseTexture {
    Lq,
    LqLite,
    Mq,
    Hq,
    VolLq,
    VolHq,
}

impl Source {
    /// 2 or 3: the dimension of the texture this source binds.
    fn dims(&self, wanted: u8) -> u8 {
        match self {
            Source::Noise(NoiseTexture::VolLq | NoiseTexture::VolHq) => 3,
            Source::User(_) => wanted,
            _ => 2,
        }
    }
}

/// The device, the queue, shared pipelines and the six noise textures. One per Engine.
pub(crate) struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter: String,
    /// Indexed by `filter as usize * 2 + wrap as usize`.
    samplers: [wgpu::Sampler; 4],
    /// Indexed by `NoiseTexture as usize`.
    noise: Vec<wgpu::TextureView>,
    /// 1x1 mid-grey stand-ins for disk textures, 2D and 3D.
    grey: [wgpu::TextureView; 2],
    grid_shader: wgpu::ShaderModule,
    draw_layout: wgpu::BindGroupLayout,
    /// Alpha, additive and multiply blending, in the order of `draw::Blend`.
    draw_pipelines: [wgpu::RenderPipeline; 3],
    blur_layout: wgpu::BindGroupLayout,
    blur_pipeline: wgpu::RenderPipeline,
    /// The sprite pipelines, made when the first sprite is drawn.
    sprites: OnceLock<sprite::SpritePass>,
    /// The first error outside an error scope, or why the device was lost; then the device is unusable.
    fault: Arc<Mutex<Option<String>>>,
}

impl Gpu {
    /// Opens an adapter and device without a surface (pollster blocks). The seed makes the noise textures.
    pub(crate) fn new(seed: u64) -> Result<Gpu, GpuError> {
        /// Parallel test runs hung while several threads created devices at once.
        #[cfg(test)]
        static CREATING: Mutex<()> = Mutex::new(());
        #[cfg(test)]
        let _creating = CREATING.lock().unwrap_or_else(PoisonError::into_inner);
        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .map_err(|e| GpuError(format!("no GPU adapter: {e}")))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("tidewarp"),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| GpuError(format!("cannot open the GPU device: {e}")))?;
        let fault = Arc::new(Mutex::new(None));
        let sink = Arc::clone(&fault);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| record(&sink, e.to_string())));
        let sink = Arc::clone(&fault);
        device.set_device_lost_callback(move |_, message| {
            record(&sink, format!("the GPU device was lost: {message}"));
        });

        let samplers = [(false, false), (false, true), (true, false), (true, true)]
            .map(|(filter, wrap)| sampler(&device, filter, wrap));
        let noise = noise::generate(seed)
            .iter()
            .zip(noise::SPECS)
            .map(|(texels, spec)| texture_with(&device, &queue, [spec.side; 2], spec.dims, texels))
            .collect();
        let grey =
            [2, 3].map(|dims| texture_with(&device, &queue, [1, 1], dims, &[128, 128, 128, 255]));

        let grid_shader = shader(&device, "grid", include_str!("grid.wgsl"));
        let draw_layout = layout(
            &device,
            &[
                texture_entry(0, wgpu::TextureViewDimension::D2),
                sampler_entry(1),
            ],
        );
        let draw_shader = shader(&device, "draw", include_str!("draw.wgsl"));
        let draw_pipelines = [
            draw::Blend::Alpha,
            draw::Blend::Additive,
            draw::Blend::Multiply,
        ]
        .map(|blend| {
            pipeline(
                &device,
                &draw_layout,
                (&draw_shader, "vs"),
                (&draw_shader, "fs"),
                &[wgpu::VertexBufferLayout {
                    array_stride: DRAW_STRIDE,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x4, 2 => Float32x2, 3 => Float32
                    ],
                }],
                Some(blend.state()),
                wgpu::ColorWrites::COLOR,
            )
        });
        let blur_layout = layout(
            &device,
            &[
                uniform_entry(0, surface::BLUR_UNIFORM_BYTES),
                texture_entry(1, wgpu::TextureViewDimension::D2),
                sampler_entry(2),
            ],
        );
        let blur_shader = shader(&device, "blur", include_str!("blur.wgsl"));
        let blur_pipeline = pipeline(
            &device,
            &blur_layout,
            (&blur_shader, "vs"),
            (&blur_shader, "fs"),
            &[],
            None,
            wgpu::ColorWrites::ALL,
        );

        let gpu = Gpu {
            adapter: adapter.get_info().name,
            device,
            queue,
            samplers,
            noise,
            grey,
            grid_shader,
            draw_layout,
            draw_pipelines,
            blur_layout,
            blur_pipeline,
            sprites: OnceLock::new(),
            fault,
        };
        gpu.check()?;
        Ok(gpu)
    }

    /// The name of the adapter the device runs on.
    pub(crate) fn adapter_name(&self) -> &str {
        &self.adapter
    }

    /// The largest canvas side the device can hold.
    pub(crate) fn max_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    #[cfg(test)]
    pub(crate) fn destroy_device(&self) {
        self.device.destroy();
    }

    /// The error that made the device unusable, if any.
    pub(crate) fn check(&self) -> Result<(), GpuError> {
        let _ = self.device.poll(wgpu::PollType::Poll);
        let fault = self.fault.lock().unwrap_or_else(PoisonError::into_inner);
        fault.as_ref().map_or(Ok(()), |e| Err(GpuError(e.clone())))
    }

    /// Marks the device unusable, keeping the first reason.
    pub(crate) fn record(&self, error: GpuError) {
        record(&self.fault, error.0);
    }

    /// Runs `f` under Validation, OutOfMemory and Internal error scopes and returns the first error.
    fn scoped<T>(&self, f: impl FnOnce() -> T) -> Result<T, GpuError> {
        self.check()?;
        let scopes = [
            wgpu::ErrorFilter::Validation,
            wgpu::ErrorFilter::OutOfMemory,
            wgpu::ErrorFilter::Internal,
        ]
        .map(|filter| self.device.push_error_scope(filter));
        let value = f();
        let mut first = None;
        for scope in scopes.into_iter().rev() {
            if let Some(e) = pollster::block_on(scope.pop()) {
                first.get_or_insert(e);
            }
        }
        match first {
            Some(e) => Err(GpuError(e.to_string())),
            None => self.check().map(|()| value),
        }
    }

    /// Uploads a disk texture, RGBA8 sampled as stored, like the canvases.
    pub(crate) fn upload(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<wgpu::TextureView, GpuError> {
        self.scoped(|| texture_with(&self.device, &self.queue, [width, height], 2, rgba))
    }

    /// Draws sprites in order over what `target` holds.
    pub(crate) fn draw_sprites(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        quads: &[SpriteQuad],
    ) {
        if quads.is_empty() {
            return;
        }
        self.sprites
            .get_or_init(|| sprite::SpritePass::new(&self.device))
            .draw(self, encoder, target, quads);
    }

    /// Uploads the field of a blend pattern, one value per pixel of an image of `size`.
    pub(crate) fn field(&self, size: [usize; 2], values: &[f32]) -> wgpu::TextureView {
        mix::field_texture(self, size.map(|side| side as u32), values)
    }

    fn sampler(&self, filter: bool, wrap: bool) -> &wgpu::Sampler {
        &self.samplers[usize::from(filter) * 2 + usize::from(wrap)]
    }
}

fn record(fault: &Mutex<Option<String>>, message: String) {
    fault
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert(message);
}

fn sampler(device: &wgpu::Device, filter: bool, wrap: bool) -> wgpu::Sampler {
    let address = if wrap {
        wgpu::AddressMode::Repeat
    } else {
        wgpu::AddressMode::ClampToEdge
    };
    let filter = if filter {
        wgpu::FilterMode::Linear
    } else {
        wgpu::FilterMode::Nearest
    };
    device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: filter,
        min_filter: filter,
        ..Default::default()
    })
}

/// A texture filled with RGBA8 texels; with `dims` 3, as deep as it is wide.
fn texture_with(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    [width, height]: [u32; 2],
    dims: u8,
    texels: &[u8],
) -> wgpu::TextureView {
    let depth = if dims == 3 { width } else { 1 };
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: depth,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: if dims == 3 {
            wgpu::TextureDimension::D3
        } else {
            wgpu::TextureDimension::D2
        },
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        texels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        size,
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// A texture the passes render into and sample from.
fn target(device: &wgpu::Device, width: u32, height: u32, copy: bool) -> wgpu::Texture {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    if copy {
        usage |= wgpu::TextureUsages::COPY_SRC;
    }
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage,
        view_formats: &[],
    })
}

fn shader(device: &wgpu::Device, label: &str, wgsl: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    })
}

fn layout(device: &wgpu::Device, entries: &[wgpu::BindGroupLayoutEntry]) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries,
    })
}

fn uniform_entry(binding: u32, size: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(size),
        },
        count: None,
    }
}

fn texture_entry(
    binding: u32,
    dimension: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: dimension,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

/// A render pipeline with one bind group that draws triangle lists into a canvas.
fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    vertex: (&wgpu::ShaderModule, &str),
    fragment: (&wgpu::ShaderModule, &str),
    buffers: &[wgpu::VertexBufferLayout<'_>],
    blend: Option<wgpu::BlendState>,
    write_mask: wgpu::ColorWrites,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    let buffers: Vec<_> = buffers.iter().cloned().map(Some).collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: vertex.0,
            entry_point: Some(vertex.1),
            compilation_options: Default::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: fragment.0,
            entry_point: Some(fragment.1),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend,
                write_mask,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
