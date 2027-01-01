//! Draws the gallery's photos in one pass, each from its own texture. iced's
//! image widget would keep them in a shared atlas that never shrinks, so closing
//! the gallery could not free their GPU memory.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Weak};

use iced::widget::shader;
use iced::{Element, Length, Rectangle, Size, mouse, wgpu};

use super::geometry::snap_footprint_to_unit;
use super::image_surface::{self, build_uniforms};

/// Bytes of one photo's uniforms, laid out like `Uniforms` in `shaders/image`.
const UNIFORM_SIZE: usize = 80;

/// The WebGPU default for `minUniformBufferOffsetAlignment`,
/// https://www.w3.org/TR/webgpu/#limits
const UNIFORM_STRIDE: usize = 256;

/// Photos the uniform buffer first has room for. It doubles when they don't fit.
const FIRST_CAPACITY: usize = 128;

/// A texture the gallery can draw. Its owner decides how long it lives.
pub trait Texture: Send + Sync + 'static {
    fn view(&self) -> Option<&wgpu::TextureView>;
    /// In texels.
    fn size(&self) -> Option<(u32, u32)>;
}

/// One photo to draw, in logical pixels from the surface's top left.
#[derive(Clone)]
pub struct Photo {
    /// Weak, since iced keeps the last frame of a window that stops drawing.
    pub texture: Weak<dyn Texture>,
    pub bounds: Rectangle,
    /// Filter the texture down to `bounds`. One made for this size, or nearly,
    /// is taken as it is, which is far cheaper.
    pub shrink: bool,
}

/// The photos of one frame, drawn in order.
pub struct Photos(pub Vec<Photo>);

impl Photos {
    pub fn view<'a, Message: 'a>(self) -> Element<'a, Message> {
        shader::Shader::new(self)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

impl<Message> shader::Program<Message> for Photos {
    type State = ();
    type Primitive = Primitive;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> Primitive {
        Primitive {
            photos: self.0.clone(),
            first_slot: AtomicU32::new(0),
        }
    }
}

pub struct Primitive {
    photos: Vec<Photo>,
    /// Where `prepare` put this primitive's uniforms, for `draw` to find.
    first_slot: AtomicU32,
}

impl std::fmt::Debug for Primitive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Primitive")
            .field("photos", &self.photos.len())
            .finish()
    }
}

impl shader::Primitive for Primitive {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &shader::Viewport,
    ) {
        let slot = pipeline.prepare(
            device,
            queue,
            &self.photos,
            *bounds,
            viewport.scale_factor(),
        );
        self.first_slot.store(slot, Ordering::Relaxed);
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        pipeline.draw(&self.photos, self.first_slot.load(Ordering::Relaxed), pass);
        true
    }
}

struct Bind {
    texture: Weak<dyn Texture>,
    group: wgpu::BindGroup,
}

pub struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// rust-gpu reserves set 0, so the shader's own bindings are set 1.
    empty: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    is_srgb: bool,
    /// Every uniform of the frame being built, written again if the buffer grows.
    frame: Vec<u8>,
    /// By texture address. The weak reference tells a freed texture from a new
    /// one at the same address.
    binds: HashMap<usize, Bind>,
}

fn address(texture: &Weak<dyn Texture>) -> usize {
    texture.as_ptr().cast::<()>() as usize
}

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let label = Some("scryglass gallery");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::SpirV(wgpu::util::make_spirv_raw(include_bytes!(
                "image_surface/image.spv"
            ))),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(UNIFORM_SIZE as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let empty_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label,
            entries: &[],
        });
        let empty = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label,
            layout: &empty_layout,
            entries: &[],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label,
            bind_group_layouts: &[&empty_layout, &layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            layout,
            sampler,
            empty,
            uniforms: uniform_buffer(device, FIRST_CAPACITY),
            is_srgb: format.is_srgb(),
            frame: Vec::new(),
            binds: HashMap::new(),
        }
    }

    fn trim(&mut self) {
        self.frame.clear();
        self.binds.retain(|_, bind| bind.texture.strong_count() > 0);
    }
}

fn uniform_buffer(device: &wgpu::Device, photos: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scryglass gallery uniforms"),
        size: (photos * UNIFORM_STRIDE) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Pipeline {
    /// Add `photos` to this frame and return the slot of the first one.
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        photos: &[Photo],
        surface: Rectangle,
        scale: f32,
    ) -> u32 {
        let start = self.frame.len();
        for photo in photos {
            let target = snapped(photo.bounds, surface, scale);
            let shrink = photo.shrink.then(|| {
                let texture = photo.texture.upgrade()?.size()?;
                Some((texture, pixels(photo.bounds.size(), scale)))
            });
            self.frame
                .extend(uniforms(target, self.is_srgb, shrink.flatten()));
        }
        if self.frame.len() as u64 > self.uniforms.size() {
            let photos = (self.frame.len() / UNIFORM_STRIDE).next_power_of_two();
            self.uniforms = uniform_buffer(device, photos);
            self.binds.clear();
            queue.write_buffer(&self.uniforms, 0, &self.frame);
        } else {
            queue.write_buffer(&self.uniforms, start as u64, &self.frame[start..]);
        }
        self.bind(device, photos);
        (start / UNIFORM_STRIDE) as u32
    }

    fn bind(&mut self, device: &wgpu::Device, photos: &[Photo]) {
        for photo in photos {
            let key = address(&photo.texture);
            let bound = self.binds.get(&key);
            if bound.is_some_and(|bind| bind.texture.ptr_eq(&photo.texture)) {
                continue;
            }
            let Some(texture) = photo.texture.upgrade() else {
                continue;
            };
            let Some(view) = texture.view() else {
                continue;
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scryglass gallery photo"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.uniforms,
                            offset: 0,
                            size: wgpu::BufferSize::new(UNIFORM_SIZE as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let texture = Arc::downgrade(&texture);
            self.binds.insert(key, Bind { texture, group });
        }
    }

    fn draw(&self, photos: &[Photo], first_slot: u32, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.empty, &[]);
        for (slot, photo) in (first_slot..).zip(photos) {
            // A freed texture must not be sampled through its old bind group.
            if photo.texture.strong_count() == 0 {
                continue;
            }
            if let Some(bind) = self.binds.get(&address(&photo.texture)) {
                pass.set_bind_group(1, &bind.group, &[slot * UNIFORM_STRIDE as u32]);
                pass.draw(0..6, 0..1);
            }
        }
    }
}

/// The physical pixels a photo of `size` covers, wherever it is on screen.
pub fn pixels(size: Size, scale: f32) -> (u32, u32) {
    let side = |length: f32| ((length * scale).round() as u32).max(1);
    (side(size.width), side(size.height))
}

/// `photo`'s edges as fractions of `surface`, moved to whole physical pixels of
/// the window so a copy of [`pixels`] size is drawn pixel for pixel.
fn snapped(photo: Rectangle, surface: Rectangle, scale: f32) -> [f32; 4] {
    let (width, height) = pixels(photo.size(), scale);
    let start = |at: f32, origin: f32| ((origin + at) * scale).round();
    let edge = |at: f32, origin: f32, length: f32| (at / scale - origin) / length;
    let left = start(photo.x, surface.x);
    let top = start(photo.y, surface.y);
    [
        edge(left, surface.x, surface.width),
        edge(top, surface.y, surface.height),
        edge(left + width as f32, surface.x, surface.width),
        edge(top + height as f32, surface.y, surface.height),
    ]
}

/// The whole texture into `target`. `shrink` has the size of the texture and of
/// the photo on screen, to filter by.
fn uniforms(
    target: [f32; 4],
    is_srgb: bool,
    shrink: Option<((u32, u32), (u32, u32))>,
) -> [u8; UNIFORM_STRIDE] {
    const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    let (kernel, bc) = shrink.map_or((0, [0.0; 2]), |_| {
        image_surface::current_kernel().shader_params()
    });
    let (texture, shown) = shrink.unwrap_or(((1, 1), (1, 1)));
    let footprint =
        |texture: u32, shown: u32| snap_footprint_to_unit(texture as f32 / shown as f32);
    let packed = build_uniforms(
        target,
        WHOLE,
        is_srgb,
        kernel,
        0,
        [footprint(texture.0, shown.0), footprint(texture.1, shown.1)],
        [texture.0 as f32, texture.1 as f32],
        bc,
    );
    let mut bytes = [0; UNIFORM_STRIDE];
    bytes[..UNIFORM_SIZE].copy_from_slice(&packed);
    bytes
}

#[cfg(test)]
mod tests {
    use iced::Point;

    use super::*;

    fn float(bytes: &[u8], index: usize) -> f32 {
        f32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn a_copy_made_to_size_is_drawn_with_one_tap() {
        let bytes = uniforms([0.1, 0.2, 0.3, 0.4], true, None);
        let floats: Vec<f32> = (0..8).map(|index| float(&bytes, index)).collect();
        assert_eq!(floats, [0.1, 0.2, 0.3, 0.4, 0.0, 0.0, 1.0, 1.0]);
        assert_eq!((bytes[32], bytes[36]), (1, 0));
        assert_eq!([float(&bytes, 12), float(&bytes, 13)], [1.0, 1.0]);
    }

    #[test]
    fn a_larger_picture_is_filtered_down() {
        let shrink = Some(((3000, 2000), (300, 199)));
        let bytes = uniforms([0.0, 0.0, 1.0, 1.0], false, shrink);
        let kernel = image_surface::current_kernel().shader_params().0;
        assert_eq!(u32::from(bytes[36]), kernel);
        assert_eq!(float(&bytes, 12), 10.0);
        assert!((float(&bytes, 13) - 2000.0 / 199.0).abs() < 1e-4);
        assert_eq!([float(&bytes, 14), float(&bytes, 15)], [3000.0, 2000.0]);
    }

    #[test]
    fn scrolling_never_changes_the_size_a_photo_is_drawn_at() {
        let surface = Rectangle::new(Point::new(0.0, 30.4), Size::new(1283.0, 717.0));
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for step in 0..50 {
                let at = Point::new(6.3, step as f32 * 7.13);
                let photo = Rectangle::new(at, Size::new(301.3, 199.4));
                let [left, top, right, bottom] = snapped(photo, surface, scale);
                let shown = (
                    ((right - left) * surface.width * scale).round() as u32,
                    ((bottom - top) * surface.height * scale).round() as u32,
                );
                assert_eq!(shown, pixels(photo.size(), scale), "{at} at {scale}x");
            }
        }
    }

    #[test]
    fn photos_land_on_whole_pixels_of_the_window() {
        let surface = Rectangle::new(Point::new(0.0, 30.4), Size::new(1283.0, 717.0));
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let photo = Rectangle::new(Point::new(6.3, 101.7), Size::new(301.2, 199.6));
            let [left, top, right, bottom] = snapped(photo, surface, scale);
            for (edge, origin, length) in [
                (left, surface.x, surface.width),
                (right, surface.x, surface.width),
                (top, surface.y, surface.height),
                (bottom, surface.y, surface.height),
            ] {
                let pixel = (edge * length + origin) * scale;
                assert!((pixel - pixel.round()).abs() < 1e-2, "{pixel} at {scale}x");
            }
        }
    }
}
