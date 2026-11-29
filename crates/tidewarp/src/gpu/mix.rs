//! Mixes the pictures of the running presets on the GPU and reads the one result back, so
//! a frame waits for the GPU once, however many presets run.

use super::surface::{read_back, render_pass};
use super::{Gpu, GpuError};
use crate::canvas::Rgb;

const UNIFORM_BYTES: u64 = 8;

/// A full image on the GPU: the display output of a preset, or a mix of two pictures.
#[derive(Debug, Clone)]
pub(crate) struct Picture {
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
}

impl Picture {
    pub(super) fn new(gpu: &Gpu, width: u32, height: u32) -> Picture {
        let texture = super::target(&gpu.device, width, height, true);
        Picture {
            view: texture.create_view(&Default::default()),
            texture,
        }
    }
}

impl Picture {
    /// Draws sprites in order over the picture.
    pub(crate) fn draw_sprites(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        quads: &[super::SpriteQuad],
    ) {
        gpu.draw_sprites(encoder, &self.view, quads);
    }
}

/// How much of the top picture a mix shows.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Weight<'a> {
    /// The same share all over the image, 0 to 1.
    Even(f32),
    /// Through a blend pattern: the share of the top picture at the mesh vertices of
    /// `blend::Mask`.
    Pattern(&'a wgpu::TextureView),
}

/// A grid of floats on the GPU, row by row from the top.
#[derive(Debug)]
pub(crate) struct Field {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Field {
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Replaces the values; `values` has one float per place of the field.
    pub(crate) fn write(&self, gpu: &Gpu, values: &[f32]) {
        let size = self.texture.size();
        gpu.queue.write_texture(
            self.texture.as_image_copy(),
            bytemuck::cast_slice(values),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: Some(size.height),
            },
            size,
        );
    }
}

/// The target of one mix in a frame, with the uniforms of that mix.
struct Slot {
    picture: Picture,
    uniform: wgpu::Buffer,
}

/// The mix pass, its targets and the buffer that frames are read back through.
pub(crate) struct Mixer {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    /// Bound when a mix has one weight for the whole image.
    no_field: Field,
    size: [u32; 2],
    slots: Vec<Slot>,
    used: usize,
    readback: wgpu::Buffer,
    /// Bytes per row in `readback`, padded to the copy alignment.
    row_bytes: u32,
}

impl Mixer {
    pub(crate) fn new(gpu: &Gpu) -> Mixer {
        let unfiltered = wgpu::BindGroupLayoutEntry {
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            ..super::texture_entry(3, wgpu::TextureViewDimension::D2)
        };
        let layout = super::layout(
            &gpu.device,
            &[
                super::uniform_entry(0, UNIFORM_BYTES),
                super::texture_entry(1, wgpu::TextureViewDimension::D2),
                super::texture_entry(2, wgpu::TextureViewDimension::D2),
                unfiltered,
            ],
        );
        let shader = super::shader(&gpu.device, "mix", include_str!("mix.wgsl"));
        let pipeline = super::pipeline(
            &gpu.device,
            &layout,
            (&shader, "vs"),
            (&shader, "fs"),
            &[],
            None,
            wgpu::ColorWrites::ALL,
        );
        let (readback, row_bytes) = readback(gpu, [1, 1]);
        Mixer {
            layout,
            pipeline,
            no_field: field_texture(gpu, [1, 1], &[0.0]),
            size: [1, 1],
            slots: Vec::new(),
            used: 0,
            readback,
            row_bytes,
        }
    }

    /// Starts a frame.
    pub(crate) fn begin(&mut self, gpu: &Gpu) -> wgpu::CommandEncoder {
        self.used = 0;
        gpu.device.create_command_encoder(&Default::default())
    }

    /// Follows the size of the pictures of this frame.
    fn fit(&mut self, gpu: &Gpu, picture: &Picture) {
        let size = [picture.texture.width(), picture.texture.height()];
        if size != self.size {
            // Polls first, so a lost device is reported as lost and not as the invalid
            // buffer it would hand out next.
            let _ = gpu.check();
            self.size = size;
            self.slots.clear();
            self.used = 0;
            (self.readback, self.row_bytes) = readback(gpu, size);
        }
    }

    /// Lays `top` over `under`: every pixel shows `top` by its weight.
    pub(crate) fn mix(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        top: &Picture,
        under: &Picture,
        weight: Weight<'_>,
    ) -> Picture {
        self.fit(gpu, top);
        if self.used == self.slots.len() {
            self.slots.push(Slot {
                picture: Picture::new(gpu, self.size[0], self.size[1]),
                uniform: super::surface::uniform_buffer(&gpu.device, UNIFORM_BYTES),
            });
        }
        let slot = &self.slots[self.used];
        self.used += 1;
        let (uniforms, field) = match weight {
            Weight::Even(share) => ([share.clamp(0.0, 1.0), 0.0], self.no_field.view()),
            Weight::Pattern(field) => ([0.0, 1.0], field),
        };
        gpu.queue
            .write_buffer(&slot.uniform, 0, bytemuck::cast_slice(&uniforms));
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot.uniform.as_entire_binding(),
                },
                texture(1, &top.view),
                texture(2, &under.view),
                texture(3, field),
            ],
        });
        let mut pass = render_pass(encoder, &slot.picture.view, true);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        slot.picture.clone()
    }

    /// Runs the frame and reads `picture` back as one color per pixel, row by row from the
    /// top (the layout `composite::composite` fills). This is the frame's one wait for the GPU.
    pub(crate) fn read(
        &mut self,
        gpu: &Gpu,
        mut encoder: wgpu::CommandEncoder,
        picture: &Picture,
        out: &mut Vec<Rgb>,
    ) {
        self.fit(gpu, picture);
        let [width, height] = self.size;
        encoder.copy_texture_to_buffer(
            picture.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.row_bytes),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([encoder.finish()]);

        out.clear();
        let (w, h) = (width as usize, height as usize);
        if !read_back(gpu, &self.readback, w, h, self.row_bytes as usize, out) {
            gpu.record(GpuError(
                "cannot read the frame back from the GPU".to_string(),
            ));
            out.clear();
            out.resize(w * h, [0.0; 3]);
        }
    }
}

fn readback(gpu: &Gpu, [width, height]: [u32; 2]) -> (wgpu::Buffer, u32) {
    let row_bytes = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row_bytes) * u64::from(height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    (buffer, row_bytes)
}

/// A field of `size` that holds `values`.
pub(super) fn field_texture(gpu: &Gpu, [width, height]: [u32; 2], values: &[f32]) -> Field {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let field = Field {
        view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
        texture,
    };
    field.write(gpu, values);
    field
}
