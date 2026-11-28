//! Draws sprites: an image on a quad, laid over a canvas or a finished picture in one of
//! the sprite blend modes.

use wgpu::{BlendFactor as Factor, BlendOperation as Operation};

use super::Gpu;
use super::surface::{render_pass, uniform_buffer};
use crate::sprite::LAST_BLEND;

const UNIFORM_BYTES: u64 = 96;

/// One sprite, ready to draw.
#[derive(Debug, Clone)]
pub(crate) struct SpriteQuad {
    pub(crate) image: wgpu::TextureView,
    /// Clip-space x and y with texture u and v, as `sprite::corners` gives them.
    pub(crate) corners: [[f32; 4]; 4],
    /// Red, green, blue and opacity.
    pub(crate) tint: [f32; 4],
    pub(crate) color_key: [f32; 3],
    /// The blend mode, 0 to [`LAST_BLEND`].
    pub(crate) blend: u8,
    /// The image repeats over the sprite; otherwise its edges do not mix with each other.
    pub(crate) repeats: bool,
}

/// How one blend mode lays a sprite over the target: the form of the fragment output in
/// `sprite.wgsl`, and the blend state that combines it with the target.
///
/// Modes 0 to 4 are MilkDrop's documented modes. Modes 5 to 10 are MilkDrop 3's
/// Multiplicative, Subtractive, Invert, Cut-off, Darken and Vivid; only their names are
/// public, so these are readings of the names.
fn mode(blend: u8) -> (f32, Option<(Factor, Factor, Operation)>) {
    const ALPHA: (Factor, Factor, Operation) =
        (Factor::SrcAlpha, Factor::OneMinusSrcAlpha, Operation::Add);
    match blend {
        // Decal: pasted on, no transparency.
        1 => (4.0, None),
        // Additive.
        2 => (3.0, Some((Factor::One, Factor::One, Operation::Add))),
        // Source color: each pixel shows by its own color.
        3 => (
            5.0,
            Some((Factor::Src, Factor::OneMinusSrc, Operation::Add)),
        ),
        // Color key.
        4 => (1.0, Some(ALPHA)),
        // Multiplicative: target times sprite.
        5 => (6.0, Some((Factor::Zero, Factor::Src, Operation::Add))),
        // Subtractive: target minus sprite.
        6 => (
            3.0,
            Some((Factor::One, Factor::One, Operation::ReverseSubtract)),
        ),
        // Invert: the sprite inverts the target, `s (1 - d) + d (1 - s)`.
        7 => (
            3.0,
            Some((Factor::OneMinusDst, Factor::OneMinusSrc, Operation::Add)),
        ),
        // Cut-off: only the bright part of the sprite.
        8 => (2.0, Some(ALPHA)),
        // Darken: the darker of target and sprite.
        9 => (6.0, Some((Factor::One, Factor::One, Operation::Min))),
        // Vivid: the sprite brightens what the target shows, `d (1 + s)`.
        10 => (3.0, Some((Factor::Dst, Factor::One, Operation::Add))),
        // Blend, and every unknown mode.
        _ => (0.0, Some(ALPHA)),
    }
}

/// The pipelines of the sprite blend modes.
pub(super) struct SpritePass {
    layout: wgpu::BindGroupLayout,
    /// Indexed by blend mode.
    pipelines: Vec<wgpu::RenderPipeline>,
}

impl SpritePass {
    pub(super) fn new(device: &wgpu::Device) -> SpritePass {
        let layout = super::layout(
            device,
            &[
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ..super::uniform_entry(0, UNIFORM_BYTES)
                },
                super::texture_entry(1, wgpu::TextureViewDimension::D2),
                super::sampler_entry(2),
            ],
        );
        let shader = super::shader(device, "sprite", include_str!("sprite.wgsl"));
        let pipelines = (0..=LAST_BLEND)
            .map(|blend| {
                let state =
                    mode(blend)
                        .1
                        .map(|(src_factor, dst_factor, operation)| wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor,
                                dst_factor,
                                operation,
                            },
                            alpha: wgpu::BlendComponent::REPLACE,
                        });
                super::pipeline(
                    device,
                    &layout,
                    (&shader, "vs"),
                    (&shader, "fs"),
                    &[],
                    state,
                    wgpu::ColorWrites::COLOR,
                )
            })
            .collect();
        SpritePass { layout, pipelines }
    }

    /// Draws `quads` in order over what `target` holds.
    pub(super) fn draw(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        quads: &[SpriteQuad],
    ) {
        let groups: Vec<_> = quads
            .iter()
            .map(|quad| {
                let blend = quad.blend.min(LAST_BLEND);
                let mut uniforms = [0.0f32; 24];
                uniforms[..16].copy_from_slice(quad.corners.as_flattened());
                uniforms[16..20].copy_from_slice(&quad.tint);
                uniforms[20..23].copy_from_slice(&quad.color_key);
                uniforms[23] = mode(blend).0;
                let buffer = uniform_buffer(&gpu.device, UNIFORM_BYTES);
                gpu.queue
                    .write_buffer(&buffer, 0, bytemuck::cast_slice(&uniforms));
                let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&quad.image),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(
                                gpu.sampler(true, quad.repeats),
                            ),
                        },
                    ],
                });
                (usize::from(blend), group)
            })
            .collect();
        let mut pass = render_pass(encoder, target, false);
        for (blend, group) in &groups {
            pass.set_pipeline(&self.pipelines[*blend]);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..6, 0..1);
        }
    }
}
