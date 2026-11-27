//! The textures and pipelines of one running preset, and the passes of a step and a frame.

use std::collections::HashMap;
use std::sync::mpsc;

use super::draw::{self, Batch, DrawVertex};
use super::{DRAW_STRIDE, GRID_STRIDE, Gpu, GpuError, Program, ProgramTexture, Source};
use crate::audio::FFT_BINS;
use crate::canvas::Rgb;
use crate::draw::DrawList;
use crate::engine::STEP_SECONDS;
use crate::vars::{FrameParams, V};
use crate::warp::Mesh;

pub(super) const BLUR_UNIFORM_BYTES: u64 = 32;
/// The Gaussian width of each blur level in texels of that level (1/2, 1/4 and 1/8 of
/// the canvas). Measured on MilkDrop 2, the levels reach 3.7, 13.9 and 26.8 canvas
/// pixels at 640x360.
const BLUR_SIGMA: [f32; 3] = [1.82, 3.48, 3.15];
/// Cells of the grid the composite shader is drawn over.
const COMP_CELLS: (usize, usize) = (32, 24);
const BLUR_LEVELS: usize = 3;
const GRID_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x2, 1 => Float32x2, 2 => Float32, 3 => Float32, 4 => Float32x3
];

/// The textures and pipelines of one running preset.
pub(crate) struct Surface {
    targets: Targets,
    /// The canvas that holds the latest image.
    current: usize,
    warp: Stage,
    comp: Stage,
    warp_grid: Grid,
    comp_grid: Grid,
    /// How many blur levels the shaders sample, 0 to 3.
    blur_levels: usize,
    /// Two passes per level: across into the level's scratch texture, then down.
    blur_uniforms: Vec<wgpu::Buffer>,
    /// Per blur pass; the first pass reads a canvas, so it has one group per canvas.
    blur_groups: Vec<Vec<wgpu::BindGroup>>,
    draw_buffer: wgpu::Buffer,
    /// Indexed by the canvas that textured triangles read.
    draw_groups: Vec<wgpu::BindGroup>,
    draw_vertices: Vec<DrawVertex>,
    batches: Vec<Batch>,
    steps: u64,
    /// The `get_fft` levels, only when a shader samples them.
    spectrum: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// Disk textures by sampler name; the others sample grey.
    user: HashMap<String, wgpu::TextureView>,
}

impl Surface {
    /// `warp` and `comp` are the preset's shaders; `None` uses the built-in shaders that match the CPU path.
    pub(crate) fn new(
        gpu: &Gpu,
        width: u32,
        height: u32,
        warp: Option<Program>,
        comp: Option<Program>,
    ) -> Result<Surface, GpuError> {
        let mut blur_levels = 0;
        let mut spectrum = false;
        for t in warp.iter().chain(&comp).flat_map(|p| &p.textures) {
            spectrum |= t.source == Source::Spectrum;
            let dims = t.source.dims(t.dims);
            if dims != t.dims || !(2..=3).contains(&dims) {
                return Err(GpuError(format!(
                    "texture binding {} samples {:?} as {}D, but it is {}D",
                    t.texture_binding, t.source, t.dims, dims
                )));
            }
            if let Source::Blur(n) = t.source {
                if !(1..=BLUR_LEVELS as u8).contains(&n) {
                    return Err(GpuError(format!("there is no blur {n}")));
                }
                blur_levels = blur_levels.max(usize::from(n));
            }
        }

        check_size(gpu, width, height)?;
        let (warp_builtin, comp_builtin) = (warp.is_none(), comp.is_none());
        gpu.scoped(|| {
            let warp = Stage::new(gpu, warp.unwrap_or_else(builtin_warp), warp_builtin);
            let comp = Stage::new(gpu, comp.unwrap_or_else(builtin_comp), comp_builtin);
            let mut surface = Surface {
                targets: Targets::new(gpu, width, height),
                current: 0,
                warp,
                comp,
                warp_grid: Grid::new(gpu, 1, 1),
                comp_grid: Grid::new(gpu, COMP_CELLS.0, COMP_CELLS.1),
                blur_levels,
                blur_uniforms: (0..BLUR_LEVELS * 2)
                    .map(|_| uniform_buffer(&gpu.device, BLUR_UNIFORM_BYTES))
                    .collect(),
                blur_groups: Vec::new(),
                draw_buffer: vertex_buffer(&gpu.device, 64 * DRAW_STRIDE),
                draw_groups: Vec::new(),
                draw_vertices: Vec::new(),
                batches: Vec::new(),
                steps: 0,
                spectrum: spectrum.then(|| spectrum_texture(&gpu.device)),
                user: HashMap::new(),
            };
            surface.bind(gpu);
            surface
        })
    }

    /// Keeps the image, stretched to the new size. On an error the old size stays.
    pub(crate) fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) -> Result<(), GpuError> {
        check_size(gpu, width, height)?;
        let targets = gpu.scoped(|| {
            let targets = Targets::new(gpu, width, height);
            let [a, b] = &self.targets.canvases;
            let [c, d] = &targets.canvases;
            copy(gpu, &[(a, c), (b, d)]);
            targets
        })?;
        let old = std::mem::replace(&mut self.targets, targets);
        if let Err(e) = gpu.scoped(|| self.bind(gpu)) {
            self.targets = old;
            let _ = gpu.scoped(|| self.bind(gpu));
            return Err(e);
        }
        Ok(())
    }

    /// Starts from the current image of `old`, so a blend into this surface has no black gap.
    pub(crate) fn start_from(&mut self, gpu: &Gpu, old: &Surface) -> Result<(), GpuError> {
        let from = &old.targets.canvases[old.current];
        let [a, b] = &self.targets.canvases;
        gpu.scoped(|| copy(gpu, &[(from, a), (from, b)]))
    }

    /// Binds disk textures by sampler name in place of the grey stand-in.
    pub(crate) fn set_user_textures(
        &mut self,
        gpu: &Gpu,
        user: HashMap<String, wgpu::TextureView>,
    ) -> Result<(), GpuError> {
        self.user = user;
        gpu.scoped(|| self.bind(gpu))
    }

    /// True when a shader samples the `get_fft` levels.
    pub(crate) fn samples_spectrum(&self) -> bool {
        self.spectrum.is_some()
    }

    /// Uploads the `get_fft` levels, [`FFT_BINS`] values in 0..1, for the next passes.
    pub(crate) fn write_spectrum(&self, gpu: &Gpu, levels: &[f32]) {
        let Some((texture, _)) = &self.spectrum else {
            return;
        };
        let texels: Vec<u8> = levels
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        gpu.queue.write_texture(
            texture.as_image_copy(),
            &texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(FFT_BINS as u32),
                rows_per_image: Some(1),
            },
            texture.size(),
        );
    }

    /// One simulation step: the warp pass from the previous canvas into the next one, then the draw list
    /// on the new canvas, then the blur chain when a shader samples blur. `warp_uniforms` are the bytes of the
    /// warp program's uniform buffer (ignored without a program). `blur_range[n]` is (min, max) of blur n+1.
    pub(crate) fn step(
        &mut self,
        gpu: &Gpu,
        mesh: &Mesh,
        params: &FrameParams,
        draw: &DrawList,
        warp_uniforms: &[u8],
        blur_range: [[f32; 2]; 3],
    ) {
        let time = self.steps as f64 * STEP_SECONDS;
        self.steps += 1;
        let (cols, rows) = mesh.cells();
        if self.warp_grid.cells != (cols, rows) {
            self.warp_grid = Grid::new(gpu, cols, rows);
        }
        self.warp_grid.write(&gpu.queue, time, |col, row| {
            (mesh.position(col, row), mesh.source(col, row))
        });
        if self.warp.builtin {
            let uniforms = builtin_warp_uniforms(params);
            self.warp.write(&gpu.queue, bytemuck::cast_slice(&uniforms));
        } else {
            self.warp.write(&gpu.queue, warp_uniforms);
        }

        let (previous, next) = (self.current, 1 - self.current);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = render_pass(&mut encoder, &self.targets.canvases[next], true);
            self.warp.draw(&mut pass, previous, &self.warp_grid);
        }
        draw::build(draw, &mut self.draw_vertices, &mut self.batches);
        if !self.draw_vertices.is_empty() {
            let bytes = self.draw_vertices.len() as u64 * DRAW_STRIDE;
            if self.draw_buffer.size() < bytes {
                self.draw_buffer = vertex_buffer(&gpu.device, bytes.next_power_of_two());
            }
            gpu.queue.write_buffer(
                &self.draw_buffer,
                0,
                bytemuck::cast_slice(&self.draw_vertices),
            );
            let mut pass = render_pass(&mut encoder, &self.targets.canvases[next], false);
            pass.set_bind_group(0, &self.draw_groups[previous], &[]);
            pass.set_vertex_buffer(0, self.draw_buffer.slice(..bytes));
            for batch in &self.batches {
                pass.set_pipeline(&gpu.draw_pipelines[batch.blend as usize]);
                pass.draw(batch.vertices.clone(), 0..1);
            }
        }
        self.current = next;
        self.blur(gpu, &mut encoder, blur_range);
        gpu.queue.submit([encoder.finish()]);
    }

    /// The display pass into an output texture, read back as one color per pixel, row by row from the top
    /// (the same layout `composite::composite` fills).
    pub(crate) fn composite(
        &mut self,
        gpu: &Gpu,
        params: &FrameParams,
        comp_uniforms: &[u8],
        out: &mut Vec<Rgb>,
    ) {
        let time = self.steps as f64 * STEP_SECONDS;
        self.comp_grid.write(&gpu.queue, time, |col, row| {
            let p = grid_position(COMP_CELLS, col, row);
            (p, p)
        });
        if self.comp.builtin {
            let uniforms = builtin_comp_uniforms(params);
            self.comp.write(&gpu.queue, bytemuck::cast_slice(&uniforms));
        } else {
            self.comp.write(&gpu.queue, comp_uniforms);
        }

        let t = &self.targets;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = render_pass(&mut encoder, &t.output_view, true);
            self.comp.draw(&mut pass, self.current, &self.comp_grid);
        }
        encoder.copy_texture_to_buffer(
            t.output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &t.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(t.row_bytes),
                    rows_per_image: Some(t.height),
                },
            },
            wgpu::Extent3d {
                width: t.width,
                height: t.height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([encoder.finish()]);

        out.clear();
        let (w, h) = (t.width as usize, t.height as usize);
        if !read_back(gpu, &t.readback, w, h, t.row_bytes as usize, out) {
            gpu.record(GpuError(
                "cannot read the frame back from the GPU".to_string(),
            ));
            out.clear();
            out.resize(w * h, [0.0; 3]);
        }
    }

    /// Makes the bind groups that depend on the size-dependent textures.
    fn bind(&mut self, gpu: &Gpu) {
        let t = &self.targets;
        let spectrum = self.spectrum.as_ref().map(|(_, view)| view);
        self.warp
            .bind(gpu, &t.canvases, &t.blurs, spectrum, &self.user);
        self.comp
            .bind(gpu, &t.canvases, &t.blurs, spectrum, &self.user);
        self.draw_groups = t
            .canvases
            .iter()
            .map(|view| {
                gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &gpu.draw_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(gpu.sampler(true, true)),
                        },
                    ],
                })
            })
            .collect();
        self.blur_groups = self
            .blur_uniforms
            .iter()
            .enumerate()
            .map(|(pass, uniform)| {
                let level = pass / 2;
                let sources: Vec<&wgpu::TextureView> = if pass % 2 == 1 {
                    vec![&t.blurs[level].scratch]
                } else if level == 0 {
                    t.canvases.iter().collect()
                } else {
                    vec![&t.blurs[level - 1].view]
                };
                sources
                    .into_iter()
                    .map(|view| blur_group(gpu, uniform, view))
                    .collect()
            })
            .collect();
    }

    /// Blur 1 from the current canvas, blur 2 from blur 1, blur 3 from blur 2, as far as the
    /// shaders need.
    fn blur(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ranges: [[f32; 2]; 3]) {
        let ranges = ranges.map(|r| {
            if r.iter().all(|v| v.is_finite()) {
                r
            } else {
                [0.0, 1.0]
            }
        });
        for level in 0..self.blur_levels {
            let blur = &self.targets.blurs[level];
            let source = if level == 0 {
                [0.0, 1.0]
            } else {
                ranges[level - 1]
            };
            let across = [1.0 / blur.size.0 as f32, 0.0];
            let down = [0.0, 1.0 / blur.size.1 as f32];
            let passes = [
                (2 * level, across, source, ranges[level], &blur.scratch),
                (2 * level + 1, down, [0.0, 1.0], [0.0, 1.0], &blur.view),
            ];
            for (pass_index, step, src, dst, target) in passes {
                let sigma = BLUR_SIGMA[level];
                let uniforms = [step[0], step[1], src[0], src[1], dst[0], dst[1], sigma, 0.0];
                gpu.queue.write_buffer(
                    &self.blur_uniforms[pass_index],
                    0,
                    bytemuck::cast_slice(&uniforms),
                );
                let groups = &self.blur_groups[pass_index];
                let group = &groups[self.current.min(groups.len() - 1)];
                let mut pass = render_pass(encoder, target, true);
                pass.set_pipeline(&gpu.blur_pipeline);
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
    }
}

/// The textures whose size follows the canvas.
struct Targets {
    width: u32,
    height: u32,
    canvases: [wgpu::TextureView; 2],
    blurs: Vec<BlurLevel>,
    output: wgpu::Texture,
    output_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    /// Bytes per row in `readback`, padded to the copy alignment.
    row_bytes: u32,
}

struct BlurLevel {
    view: wgpu::TextureView,
    /// Holds the result of the pass across, for the pass down.
    scratch: wgpu::TextureView,
    size: (u32, u32),
}

impl Targets {
    fn new(gpu: &Gpu, width: u32, height: u32) -> Targets {
        let (width, height) = (width.max(1), height.max(1));
        let view = |w: u32, h: u32| {
            super::target(&gpu.device, w, h, false).create_view(&Default::default())
        };
        let blurs = (1..=BLUR_LEVELS as u32)
            .map(|n| {
                let size = ((width >> n).max(1), (height >> n).max(1));
                BlurLevel {
                    view: view(size.0, size.1),
                    scratch: view(size.0, size.1),
                    size,
                }
            })
            .collect();
        let output = super::target(&gpu.device, width, height, true);
        let row_bytes = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        Targets {
            width,
            height,
            canvases: [view(width, height), view(width, height)],
            blurs,
            output_view: output.create_view(&Default::default()),
            output,
            readback: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row_bytes) * u64::from(height),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            row_bytes,
        }
    }
}

/// A program compiled into a pipeline, with one bind group per canvas it can read as Main.
struct Stage {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    textures: Vec<ProgramTexture>,
    uniform: Option<(u32, wgpu::Buffer)>,
    /// The built-in shaders take their uniforms from the frame parameters.
    builtin: bool,
    /// Indexed by the canvas that Main reads.
    groups: Vec<wgpu::BindGroup>,
}

impl Stage {
    fn new(gpu: &Gpu, program: Program, builtin: bool) -> Stage {
        let mut entries = Vec::new();
        if let Some((binding, size)) = program.uniform {
            entries.push(super::uniform_entry(binding, u64::from(size)));
        }
        for t in &program.textures {
            let dimension = if t.dims == 3 {
                wgpu::TextureViewDimension::D3
            } else {
                wgpu::TextureViewDimension::D2
            };
            entries.push(super::texture_entry(t.texture_binding, dimension));
            entries.push(super::sampler_entry(t.sampler_binding));
        }
        let layout = super::layout(&gpu.device, &entries);
        let module = super::shader(&gpu.device, "preset", &program.wgsl);
        let pipeline = super::pipeline(
            &gpu.device,
            &layout,
            (&gpu.grid_shader, "main"),
            (&module, &program.entry),
            &[wgpu::VertexBufferLayout {
                array_stride: GRID_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &GRID_ATTRIBUTES,
            }],
            None,
            wgpu::ColorWrites::ALL,
        );
        let uniform = program
            .uniform
            .map(|(binding, size)| (binding, uniform_buffer(&gpu.device, u64::from(size))));
        Stage {
            pipeline,
            layout,
            textures: program.textures,
            uniform,
            builtin,
            groups: Vec::new(),
        }
    }

    fn bind(
        &mut self,
        gpu: &Gpu,
        canvases: &[wgpu::TextureView; 2],
        blurs: &[BlurLevel],
        spectrum: Option<&wgpu::TextureView>,
        user: &HashMap<String, wgpu::TextureView>,
    ) {
        self.groups = canvases
            .iter()
            .map(|main| {
                let mut entries = Vec::new();
                if let Some((binding, buffer)) = &self.uniform {
                    entries.push(wgpu::BindGroupEntry {
                        binding: *binding,
                        resource: buffer.as_entire_binding(),
                    });
                }
                for t in &self.textures {
                    let view = match &t.source {
                        Source::Main => main,
                        Source::Blur(n) => &blurs[usize::from(*n) - 1].view,
                        Source::Noise(noise) => &gpu.noise[*noise as usize],
                        Source::Spectrum => spectrum.unwrap_or(&gpu.grey[0]),
                        Source::User(name) if t.dims == 2 => user.get(name).unwrap_or(&gpu.grey[0]),
                        Source::User(_) => &gpu.grey[1],
                    };
                    entries.push(wgpu::BindGroupEntry {
                        binding: t.texture_binding,
                        resource: wgpu::BindingResource::TextureView(view),
                    });
                    entries.push(wgpu::BindGroupEntry {
                        binding: t.sampler_binding,
                        resource: wgpu::BindingResource::Sampler(gpu.sampler(t.filter, t.wrap)),
                    });
                }
                gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.layout,
                    entries: &entries,
                })
            })
            .collect();
    }

    /// Writes `bytes` into the uniform buffer, cut or padded with zeros to its size.
    fn write(&self, queue: &wgpu::Queue, bytes: &[u8]) {
        if let Some((_, buffer)) = &self.uniform {
            let mut data = vec![0u8; buffer.size() as usize];
            let n = bytes.len().min(data.len());
            data[..n].copy_from_slice(&bytes[..n]);
            queue.write_buffer(buffer, 0, &data);
        }
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, main: usize, grid: &Grid) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.groups[main], &[]);
        grid.draw(pass);
    }
}

/// A grid of points with per-vertex inputs, two triangles per cell.
struct Grid {
    cells: (usize, usize),
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    data: Vec<[f32; 9]>,
}

impl Grid {
    fn new(gpu: &Gpu, cols: usize, rows: usize) -> Grid {
        let at = |col: usize, row: usize| (row * (cols + 1) + col) as u32;
        let mut indices = Vec::with_capacity(cols * rows * 6);
        for row in 0..rows {
            for col in 0..cols {
                let (a, b) = (at(col, row), at(col + 1, row));
                let (c, d) = (at(col, row + 1), at(col + 1, row + 1));
                indices.extend([a, b, d, a, d, c]);
            }
        }
        // create_buffer_init panics on a lost device; an empty buffer and a write do not.
        let index_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (indices.len() * 4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue
            .write_buffer(&index_buffer, 0, bytemuck::cast_slice(&indices));
        Grid {
            cells: (cols, rows),
            vertices: vertex_buffer(&gpu.device, ((cols + 1) * (rows + 1)) as u64 * GRID_STRIDE),
            indices: index_buffer,
            index_count: indices.len() as u32,
            data: Vec::new(),
        }
    }

    /// Fills the vertices from `point`, which gives the screen position and uv of a grid point.
    fn write(
        &mut self,
        queue: &wgpu::Queue,
        time: f64,
        point: impl Fn(usize, usize) -> ([f64; 2], [f64; 2]),
    ) {
        self.data.clear();
        let (cols, rows) = self.cells;
        for row in 0..=rows {
            for col in 0..=cols {
                let (p, uv) = point(col, row);
                let (rad, ang) = rad_ang(p);
                let [r, g, b] = hue(p, time);
                self.data.push([
                    p[0] as f32,
                    p[1] as f32,
                    uv[0] as f32,
                    uv[1] as f32,
                    rad,
                    ang,
                    r,
                    g,
                    b,
                ]);
            }
        }
        queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&self.data));
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }
}

fn check_size(gpu: &Gpu, width: u32, height: u32) -> Result<(), GpuError> {
    let side = gpu.max_side();
    if width.max(height) > side {
        return Err(GpuError(format!(
            "{width}x{height} is larger than the GPU limit of {side} per side"
        )));
    }
    Ok(())
}

/// Draws each source canvas stretched over its target canvas.
fn copy(gpu: &Gpu, pairs: &[(&wgpu::TextureView, &wgpu::TextureView)]) {
    let identity: [f32; 8] = [0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0];
    let uniform = uniform_buffer(&gpu.device, BLUR_UNIFORM_BYTES);
    gpu.queue
        .write_buffer(&uniform, 0, bytemuck::cast_slice(&identity));
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    for (from, to) in pairs {
        let group = blur_group(gpu, &uniform, from);
        let mut pass = render_pass(&mut encoder, to, true);
        pass.set_pipeline(&gpu.blur_pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
}

fn grid_position(cells: (usize, usize), col: usize, row: usize) -> [f64; 2] {
    [col as f64 / cells.0 as f64, row as f64 / cells.1 as f64]
}

/// The radius and angle of a screen point, as the per-vertex equations see them.
fn rad_ang(p: [f64; 2]) -> (f32, f32) {
    let (du, dv) = (p[0] - 0.5, 0.5 - p[1]);
    let rad = (du * du + dv * dv).sqrt() / std::f64::consts::FRAC_1_SQRT_2;
    let ang = dv.atan2(du).rem_euclid(std::f64::consts::TAU);
    (rad as f32, ang as f32)
}

/// MilkDrop 1's hue effect: a soft color that drifts across the screen and slowly over time.
fn hue(p: [f64; 2], time: f64) -> [f32; 3] {
    let phase = time * 0.02 + p[0] * 0.35 + p[1] * 0.2;
    std::array::from_fn(|k| {
        let turn = std::f64::consts::TAU * (phase + k as f64 / 3.0);
        (0.6 + 0.4 * turn.cos()) as f32
    })
}

/// One row of [`FFT_BINS`] R8 texels, zero until the first step writes it.
fn spectrum_texture(device: &wgpu::Device) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: FFT_BINS as u32,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

fn builtin_texture(texture_binding: u32, wrap: bool) -> ProgramTexture {
    ProgramTexture {
        texture_binding,
        sampler_binding: texture_binding + 1,
        source: Source::Main,
        filter: true,
        wrap,
        dims: 2,
    }
}

fn builtin_warp() -> Program {
    Program {
        wgsl: include_str!("warp.wgsl").into(),
        entry: "main".into(),
        uniform: Some((0, 16)),
        textures: vec![builtin_texture(1, true), builtin_texture(3, false)],
    }
}

fn builtin_comp() -> Program {
    Program {
        wgsl: include_str!("comp.wgsl").into(),
        entry: "main".into(),
        uniform: Some((0, 48)),
        textures: vec![builtin_texture(1, false)],
    }
}

fn builtin_warp_uniforms(params: &FrameParams) -> [f32; 4] {
    let decay = params.get(V::decay).clamp(0.0, 1.0) as f32;
    let bias = if decay < 1.0 { 0.5 / 255.0 } else { 0.0 };
    [decay, bias, flag(params.on(V::wrap)), 0.0]
}

fn builtin_comp_uniforms(params: &FrameParams) -> [f32; 12] {
    let orient = params.get(V::echo_orient).floor().rem_euclid(4.0) as u8;
    [
        params.get(V::echo_alpha).clamp(0.0, 1.0) as f32,
        params.get(V::echo_zoom).abs().max(1e-3) as f32,
        flag(orient & 1 != 0),
        flag(orient & 2 != 0),
        params.get(V::gamma).clamp(0.0, 8.0) as f32,
        flag(params.on(V::brighten)),
        flag(params.on(V::darken)),
        flag(params.on(V::solarize)),
        flag(params.on(V::invert)),
        0.0,
        0.0,
        0.0,
    ]
}

fn flag(on: bool) -> f32 {
    if on { 1.0 } else { 0.0 }
}

fn uniform_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: size.max(16).next_multiple_of(16),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn vertex_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn blur_group(gpu: &Gpu, uniform: &wgpu::Buffer, source: &wgpu::TextureView) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &gpu.blur_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(source),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(gpu.sampler(true, false)),
            },
        ],
    })
}

fn render_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    clear: bool,
) -> wgpu::RenderPass<'e> {
    let load = if clear {
        wgpu::LoadOp::Clear(wgpu::Color::BLACK)
    } else {
        wgpu::LoadOp::Load
    };
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// Maps `buffer`, waits for it and appends its `width` by `height` RGBA8 pixels to `out`.
fn read_back(
    gpu: &Gpu,
    buffer: &wgpu::Buffer,
    width: usize,
    height: usize,
    row_bytes: usize,
    out: &mut Vec<Rgb>,
) -> bool {
    let slice = buffer.slice(..);
    let (sender, receiver) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    if gpu
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .is_err()
        || !matches!(receiver.try_recv(), Ok(Ok(())))
    {
        return false;
    }
    let read = match slice.get_mapped_range() {
        Ok(data) => {
            out.reserve(width * height);
            for row in data.chunks(row_bytes).take(height) {
                out.extend(
                    row[..width * 4]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0)),
                );
            }
            true
        }
        Err(_) => false,
    };
    buffer.unmap();
    read
}

#[cfg(test)]
mod tests;
