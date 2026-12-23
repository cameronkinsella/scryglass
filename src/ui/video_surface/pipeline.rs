//! Persistent GPU state for the video surface: the render pipeline, the
//! plane textures (reused across frames, recreated only on a resize), the
//! samplers, and the per-frame uniform buffer. The YUV-to-RGB conversion
//! runs in the shader, so playback never pays for a CPU color conversion.

use std::collections::HashMap;

use iced::wgpu;
use iced::widget::shader;

use crate::video::{VideoFrame, YuvFormat, YuvMatrix, YuvRange};

/// Persistent GPU state shared by every video frame.
pub struct VideoPipeline {
    pipeline: wgpu::RenderPipeline,
    /// The factor-aware Mitchell downscale pipeline (`fs_hq`), selected when
    /// high-quality scaling is on. Built once alongside `pipeline` so the toggle is
    /// a pipeline swap at draw time, not a per-frame branch.
    pipeline_hq: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// Bound at slot 0. The real bindings are at set 1.
    empty_bind: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    sampler_linear: wgpu::Sampler,
    sampler_nearest: wgpu::Sampler,
    is_srgb: bool,
    /// Whether the current frame draws through the nearest sampler, resolved
    /// per prepare() from the placement zoom (like the uniforms), since the
    /// primitive cannot carry prepare-time results into draw.
    nearest: bool,
    /// Plane textures keyed by session, so two windows playing at once each
    /// keep their own planes instead of thrashing one slot every frame. One
    /// pipeline serves the whole app (the runtime stores it per primitive
    /// type, not per window).
    textures: HashMap<u64, YuvTextures>,
    /// Scratch buffers for the keep-alive, allocated on first use.
    keepalive: Option<(wgpu::Buffer, wgpu::Buffer)>,
}

/// Per-frame copy size, enough to hold the memory clock off its floor.
const KEEP_ALIVE_BYTES: u64 = 16 * 1024 * 1024;

/// Shared-trim generations a session's planes survive without a prepare.
/// trim() runs once per window frame, so the allowance has to outlast a
/// paused session's redraw gaps under another window's vsync cadence.
const MAX_IDLE_TRIMS: u32 = 600;

struct YuvTextures {
    width: u32,
    height: u32,
    chroma_width: u32,
    chroma_height: u32,
    format: YuvFormat,
    y: wgpu::Texture,
    u: wgpu::Texture,
    v: wgpu::Texture,
    bind_linear: wgpu::BindGroup,
    bind_nearest: wgpu::BindGroup,
    /// The frame currently uploaded into the planes.
    last_id: Option<u64>,
    /// Trims since this session last prepared, for the age-out.
    idle_trims: u32,
}

const UNIFORM_SIZE: usize = 80;

impl shader::Pipeline for VideoPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scryglass video yuv"),
            source: wgpu::ShaderSource::SpirV(wgpu::util::make_spirv_raw(YUV_SPV)),
        });

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scryglass video bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                plane_entry(1),
                plane_entry(2),
                plane_entry(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        // Empty layout for set 0 (rust-gpu reserves it).
        let empty_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scryglass video empty set"),
            entries: &[],
        });
        let empty_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scryglass video empty set"),
            layout: &empty_layout,
            entries: &[],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scryglass video pipeline layout"),
            bind_group_layouts: &[&empty_layout, &layout],
            push_constant_ranges: &[],
        });

        // Both fragment entry points share the vertex stage, layout, and target. The
        // HQ toggle picks between them at draw time.
        let make_pipeline = |entry: &'static str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scryglass video pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let pipeline = make_pipeline("fs");
        let pipeline_hq = make_pipeline("fs_hq");

        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scryglass video uniforms"),
            size: UNIFORM_SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            pipeline_hq,
            layout,
            empty_bind,
            uniforms,
            sampler_linear: device.create_sampler(&sampler_desc(wgpu::FilterMode::Linear)),
            sampler_nearest: device.create_sampler(&sampler_desc(wgpu::FilterMode::Nearest)),
            is_srgb: format.is_srgb(),
            nearest: false,
            textures: HashMap::new(),
            keepalive: None,
        }
    }

    /// Runs once per window frame on the app-wide pipeline. Ages out the
    /// plane textures of sessions that stopped preparing (closed windows,
    /// replaced videos) without evicting a paused session between its
    /// sparse redraws.
    fn trim(&mut self) {
        self.textures.retain(|_, t| {
            t.idle_trims = t.idle_trims.saturating_add(1);
            t.idle_trims <= MAX_IDLE_TRIMS
        });
    }
}

impl VideoPipeline {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        session: u64,
        frame: &VideoFrame,
        dst: [f32; 4],
        src: [f32; 4],
        footprint: [f32; 2],
        turns: u8,
        nearest: bool,
    ) {
        self.nearest = nearest;
        // Hold the memory clock up once decode has stuttered. See
        // `gpu_keepalive`.
        if crate::gpu_keepalive::needed() {
            self.keep_gpu_awake(device, queue);
        }

        let stale = match self.textures.get(&session) {
            Some(t) => {
                t.width != frame.width
                    || t.height != frame.height
                    || t.chroma_width != frame.chroma_width
                    || t.chroma_height != frame.chroma_height
                    || t.format != frame.format
            }
            None => true,
        };
        if stale {
            let textures = self.create_textures(device, frame);
            self.textures.insert(session, textures);
        }

        let textures = self
            .textures
            .get_mut(&session)
            .expect("textures just created");
        textures.idle_trims = 0;
        if textures.last_id != Some(frame.id) {
            write_plane(
                queue,
                &textures.y,
                frame.width,
                frame.height,
                frame.width,
                &frame.y,
            );
            match frame.format {
                YuvFormat::I420 => {
                    write_plane(
                        queue,
                        &textures.u,
                        frame.chroma_width,
                        frame.chroma_height,
                        frame.chroma_width,
                        &frame.u,
                    );
                    write_plane(
                        queue,
                        &textures.v,
                        frame.chroma_width,
                        frame.chroma_height,
                        frame.chroma_width,
                        &frame.v,
                    );
                }
                // Interleaved UV in one Rg8 texture: two bytes per sample.
                YuvFormat::Nv12 => {
                    write_plane(
                        queue,
                        &textures.u,
                        frame.chroma_width,
                        frame.chroma_height,
                        frame.chroma_width * 2,
                        &frame.u,
                    );
                }
            }
            textures.last_id = Some(frame.id);
        }

        queue.write_buffer(
            &self.uniforms,
            0,
            &build_uniforms(dst, src, frame, self.is_srgb, footprint, turns),
        );
    }

    /// A small memory copy per frame, enough traffic to keep the clock up.
    /// See `gpu_keepalive`.
    fn keep_gpu_awake(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let pair = self.keepalive.get_or_insert_with(|| {
            let buffer = |label| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: KEEP_ALIVE_BYTES,
                    usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            };
            (
                buffer("scryglass keepalive src"),
                buffer("scryglass keepalive dst"),
            )
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("scryglass keepalive"),
        });
        encoder.copy_buffer_to_buffer(&pair.0, 0, &pair.1, 0, KEEP_ALIVE_BYTES);
        queue.submit(std::iter::once(encoder.finish()));
    }

    fn create_textures(&self, device: &wgpu::Device, frame: &VideoFrame) -> YuvTextures {
        let r8 = wgpu::TextureFormat::R8Unorm;
        let y = plane_texture(device, frame.width, frame.height, r8, "scryglass video y");
        let (u, v) = match frame.format {
            YuvFormat::I420 => (
                plane_texture(
                    device,
                    frame.chroma_width,
                    frame.chroma_height,
                    r8,
                    "scryglass video u",
                ),
                plane_texture(
                    device,
                    frame.chroma_width,
                    frame.chroma_height,
                    r8,
                    "scryglass video v",
                ),
            ),
            // NV12: interleaved UV in one Rg8 texture. v is an unused stub.
            YuvFormat::Nv12 => (
                plane_texture(
                    device,
                    frame.chroma_width,
                    frame.chroma_height,
                    wgpu::TextureFormat::Rg8Unorm,
                    "scryglass video uv",
                ),
                plane_texture(device, 1, 1, r8, "scryglass video v unused"),
            ),
        };
        let yv = y.create_view(&wgpu::TextureViewDescriptor::default());
        let uv = u.create_view(&wgpu::TextureViewDescriptor::default());
        let vv = v.create_view(&wgpu::TextureViewDescriptor::default());

        let bind = |sampler: &wgpu::Sampler| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scryglass video bind group"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniforms.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&yv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&uv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&vv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            })
        };

        YuvTextures {
            width: frame.width,
            height: frame.height,
            chroma_width: frame.chroma_width,
            chroma_height: frame.chroma_height,
            format: frame.format,
            bind_linear: bind(&self.sampler_linear),
            bind_nearest: bind(&self.sampler_nearest),
            y,
            u,
            v,
            last_id: None,
            idle_trims: 0,
        }
    }

    pub(super) fn draw(
        &self,
        render_pass: &mut wgpu::RenderPass<'_>,
        session: u64,
        high_quality: bool,
    ) {
        let Some(textures) = self.textures.get(&session) else {
            return;
        };
        let bind = if self.nearest {
            &textures.bind_nearest
        } else {
            &textures.bind_linear
        };
        let pipeline = if high_quality {
            &self.pipeline_hq
        } else {
            &self.pipeline
        };
        render_pass.set_pipeline(pipeline);
        render_pass.set_bind_group(0, &self.empty_bind, &[]);
        render_pass.set_bind_group(1, bind, &[]);
        render_pass.draw(0..6, 0..1);
    }
}

fn plane_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn plane_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    label: &str,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn write_plane(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    bytes_per_row: u32,
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(bytes_per_row),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

fn sampler_desc(filter: wgpu::FilterMode) -> wgpu::SamplerDescriptor<'static> {
    wgpu::SamplerDescriptor {
        label: Some("scryglass video sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: filter,
        min_filter: filter,
        mipmap_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    }
}

/// Pack the per-frame uniform block: geometry rects, color parameters, the
/// downscale footprint plus luma plane size that `fs_hq` reads, and the display
/// rotation. Layout matches the shader `Uniforms` struct exactly, whose 16-byte
/// alignment pads the end.
fn build_uniforms(
    dst: [f32; 4],
    src: [f32; 4],
    frame: &VideoFrame,
    is_srgb: bool,
    footprint: [f32; 2],
    turns: u8,
) -> [u8; UNIFORM_SIZE] {
    let mut buf = [0u8; UNIFORM_SIZE];
    let floats = [
        dst[0], dst[1], dst[2], dst[3], src[0], src[1], src[2], src[3],
    ];
    for (i, f) in floats.iter().enumerate() {
        buf[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
    }
    let matrix: u32 = match frame.matrix {
        YuvMatrix::Bt709 => 1,
        YuvMatrix::Bt601 => 0,
    };
    let full: u32 = match frame.range {
        YuvRange::Full => 1,
        YuvRange::Limited => 0,
    };
    let format: u32 = match frame.format {
        YuvFormat::Nv12 => 1,
        YuvFormat::I420 => 0,
    };
    buf[32..36].copy_from_slice(&matrix.to_le_bytes());
    buf[36..40].copy_from_slice(&full.to_le_bytes());
    buf[40..44].copy_from_slice(&(is_srgb as u32).to_le_bytes());
    buf[44..48].copy_from_slice(&format.to_le_bytes());
    buf[48..52].copy_from_slice(&footprint[0].to_le_bytes());
    buf[52..56].copy_from_slice(&footprint[1].to_le_bytes());
    buf[56..60].copy_from_slice(&(frame.width as f32).to_le_bytes());
    buf[60..64].copy_from_slice(&(frame.height as f32).to_le_bytes());
    buf[64..68].copy_from_slice(&u32::from(turns).to_le_bytes());
    buf
}

const YUV_SPV: &[u8] = include_bytes!("yuv.spv");

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn frame(matrix: YuvMatrix, range: YuvRange, format: YuvFormat) -> VideoFrame {
        VideoFrame {
            id: 0,
            width: 2,
            height: 2,
            chroma_width: 1,
            chroma_height: 1,
            format,
            y: vec![],
            u: vec![],
            v: vec![],
            matrix,
            range,
            rotation: 0,
            timestamp: Duration::ZERO,
        }
    }

    fn u32_at(buf: &[u8; UNIFORM_SIZE], offset: usize) -> u32 {
        u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap())
    }

    fn f32_at(buf: &[u8; UNIFORM_SIZE], offset: usize) -> f32 {
        f32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn packs_dst_src_flags_then_footprint_luma_size_and_turns() {
        let dst = [0.1, 0.2, 0.3, 0.4];
        let src = [0.5, 0.6, 0.7, 0.8];
        let buf = build_uniforms(
            dst,
            src,
            &frame(YuvMatrix::Bt709, YuvRange::Full, YuvFormat::Nv12),
            true,
            [1.5, 2.0],
            3,
        );
        for (i, v) in dst.iter().chain(src.iter()).enumerate() {
            assert_eq!(f32_at(&buf, i * 4), *v);
        }
        assert_eq!(u32_at(&buf, 32), 1, "bt709");
        assert_eq!(u32_at(&buf, 36), 1, "full range");
        assert_eq!(u32_at(&buf, 40), 1, "srgb target");
        assert_eq!(u32_at(&buf, 44), 1, "nv12");
        assert_eq!(f32_at(&buf, 48), 1.5, "footprint x");
        assert_eq!(f32_at(&buf, 52), 2.0, "footprint y");
        // Luma plane size comes from the frame (2x2 in the fixture).
        assert_eq!(f32_at(&buf, 56), 2.0, "luma width");
        assert_eq!(f32_at(&buf, 60), 2.0, "luma height");
        assert_eq!(u32_at(&buf, 64), 3, "turns");
    }

    #[test]
    fn bt601_limited_i420_on_linear_target_are_all_zero_flags() {
        let buf = build_uniforms(
            [0.0; 4],
            [0.0; 4],
            &frame(YuvMatrix::Bt601, YuvRange::Limited, YuvFormat::I420),
            false,
            [1.0, 1.0],
            0,
        );
        assert_eq!(u32_at(&buf, 32), 0);
        assert_eq!(u32_at(&buf, 36), 0);
        assert_eq!(u32_at(&buf, 40), 0);
        assert_eq!(u32_at(&buf, 44), 0);
    }
}
