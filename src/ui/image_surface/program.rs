//! The iced shader-widget glue for stills and animations: a `Program` that
//! places the current frame and a `Primitive` that hands the per-draw work to the
//! pipeline. Zoom, pan, and fit reuse the shared display geometry, so stills,
//! animations, and video share one path and never diverge.

use std::sync::{Arc, Weak};

use iced::widget::shader;
use iced::{Element, Length, Rectangle, Size, mouse, wgpu};

use super::pipeline::{ImagePipeline, Keepalive, ResidentImage};
use crate::app::Message;
use crate::app::update::view_target;
use crate::app::viewer_math::compute_zoom;
use crate::config::{DownscaleKernel, ZoomMode};
use crate::media::registry::MAX_TEXTURE_DIM;
use crate::ui::geometry::{
    self, SurfacePlacement, near_one_to_one, snap_footprint_to_unit, snap_placement_to_pixels,
    texture_axes, turned_size,
};

/// Build the image surface element at the given zoom/pan, drawing the resident
/// `texture` directly (read live from the store's shared cell for stills, or the
/// current frame's keepalive for animations, so a black screen is impossible).
/// `None` is the degenerate warmup case that draws nothing. `turns` is the quarter
/// turns clockwise from the texture to the display, and `original` the true size
/// after them. A tile pyramid only draws unturned. Fills the image area
/// like the placeholder and video paths do.
///
/// The geometry is resolved at draw time from iced's real widget size, not from the
/// app's viewport estimate, so a fast resize never draws a frame-stale placement.
#[allow(clippy::too_many_arguments)]
pub fn view(
    window: iced::window::Id,
    texture: Option<Keepalive>,
    original: (u32, u32),
    turns: u8,
    zoom: f32,
    pan: (f32, f32),
    pixelated: bool,
    kernel: DownscaleKernel,
    zoom_mode: ZoomMode,
    manual_zoom: bool,
) -> Element<'static, Message> {
    shader::Shader::new(ImageSurface::new(
        window,
        texture,
        original,
        turns,
        zoom,
        pan,
        pixelated,
        kernel,
        zoom_mode,
        manual_zoom,
    ))
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// A no-op surface that draws nothing but makes iced build the image pipeline
/// (and its upload thread) up front, so an early decode never races the worker.
pub fn warmup() -> Element<'static, Message> {
    shader::Shader::new(ImageSurface::warmup())
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The shader program: the texture to show plus the raw zoom/pan inputs. The
/// placement is resolved per frame in `prepare` from iced's real widget size, not
/// stored here, so it can never lag the size actually being drawn into.
struct ImageSurface {
    /// The window this surface draws in, so a tiled draw stamps under its own
    /// id and the demand pass reads back this window's own draw.
    window: iced::window::Id,
    /// The resident texture to draw, or `None` for the warmup surface. Weak,
    /// because iced keeps the last widget tree and primitive of a window that
    /// stops redrawing (a minimized one): a strong ref here would pin VRAM the
    /// decay freed. The store owns the texture. Draws upgrade per frame.
    texture: Option<Weak<ResidentImage>>,
    original: (u32, u32),
    /// Quarter turns clockwise from the texture to the display.
    turns: u8,
    zoom: f32,
    pan: (f32, f32),
    kernel: DownscaleKernel,
    zoom_mode: ZoomMode,
    manual_zoom: bool,
    /// The resident texture's texel size, fed into the shader uniform.
    tex_size: [f32; 2],
    /// Crisp-pixel magnification, decided from the zoom (never above 1 for a fit),
    /// so `draw` can pick the sampler without the render-time size.
    nearest: bool,
}

impl ImageSurface {
    #[allow(clippy::too_many_arguments)]
    fn new(
        window: iced::window::Id,
        texture: Option<Keepalive>,
        original: (u32, u32),
        turns: u8,
        zoom: f32,
        pan: (f32, f32),
        pixelated: bool,
        kernel: DownscaleKernel,
        zoom_mode: ZoomMode,
        manual_zoom: bool,
    ) -> Self {
        // The texel size comes from the resident texture (a view-res copy is already
        // smaller) or a pyramid's substrate (a budget-clamped decode is smaller than
        // the true dims), falling back to the original dims for the tokenless test
        // keepalive.
        let tex_dims = texture
            .as_ref()
            .and_then(|t| t.size().or_else(|| t.tiles().map(|set| set.original())))
            .unwrap_or(original);
        Self {
            window,
            texture: texture.as_ref().map(Arc::downgrade),
            original,
            turns: turns % 4,
            zoom,
            pan,
            kernel,
            zoom_mode,
            manual_zoom,
            tex_size: [tex_dims.0 as f32, tex_dims.1 as f32],
            nearest: pixelated && zoom > 1.0,
        }
    }

    /// A degenerate surface that builds the pipeline but draws nothing.
    fn warmup() -> Self {
        Self {
            // Warmup never reaches the tiled prepare path, so this id is unused.
            window: iced::window::Id::unique(),
            texture: None,
            original: (0, 0),
            turns: 0,
            zoom: 1.0,
            pan: (0.0, 0.0),
            kernel: DownscaleKernel::default(),
            zoom_mode: ZoomMode::default(),
            manual_zoom: false,
            tex_size: [1.0, 1.0],
            nearest: false,
        }
    }
}

impl<T> shader::Program<T> for ImageSurface {
    type State = ();
    type Primitive = ImagePrimitive;

    fn draw(
        &self,
        _state: &Self::State,
        _cursor: mouse::Cursor,
        _bounds: Rectangle,
    ) -> ImagePrimitive {
        ImagePrimitive {
            window: self.window,
            texture: self.texture.clone(),
            original: self.original,
            turns: self.turns,
            zoom: self.zoom,
            pan: self.pan,
            kernel: self.kernel,
            zoom_mode: self.zoom_mode,
            manual_zoom: self.manual_zoom,
            tex_size: self.tex_size,
            nearest: self.nearest,
        }
    }
}

/// One frame's worth of work handed to the renderer.
pub struct ImagePrimitive {
    /// The window this draw belongs to, so a tiled prepare stamps under its
    /// own id and the demand pass reads back this window's own draw.
    window: iced::window::Id,
    /// The resident texture to draw. Weak like the surface's (iced retains the
    /// last primitive of a window that stops redrawing). Prepare and draw
    /// upgrade it, and the store cannot free it between them because no update
    /// runs mid-frame.
    texture: Option<Weak<ResidentImage>>,
    original: (u32, u32),
    /// Quarter turns clockwise from the texture to the display.
    turns: u8,
    zoom: f32,
    pan: (f32, f32),
    kernel: DownscaleKernel,
    zoom_mode: ZoomMode,
    manual_zoom: bool,
    tex_size: [f32; 2],
    nearest: bool,
}

impl ImagePrimitive {
    /// The zoom drawn at in `viewport`: the manual zoom, or the fit recomputed
    /// from the render-time size.
    fn resolved_zoom(&self, viewport: (f32, f32)) -> f32 {
        if self.manual_zoom {
            self.zoom
        } else {
            compute_zoom(
                self.zoom_mode,
                self.original.0,
                self.original.1,
                Size::new(viewport.0, viewport.1),
            )
        }
    }

    /// Resolve the placement for the render-time image-area size (`bounds`).
    fn placement(&self, viewport: (f32, f32)) -> SurfacePlacement {
        SurfacePlacement::new(
            self.resolved_zoom(viewport),
            self.pan,
            viewport,
            self.original,
        )
    }

    /// The displayed size of the view-res copy a demote would bake at this zoom.
    /// `None` when the view is not shrunk, or past the texture limit, where the
    /// tile pyramid keeps its own grid.
    fn view_res_size(&self, viewport: (f32, f32), scale: f32) -> Option<(u32, u32)> {
        let zoom = self.resolved_zoom(viewport);
        let fits = self.original.0.max(self.original.1) <= MAX_TEXTURE_DIM;
        (fits && zoom * scale < 1.0).then(|| view_target(self.original, zoom, scale))
    }

    /// Resolve how `placement` samples the texture on the physical pixel grid.
    /// `viewport` is the image area in logical pixels and `origin` its physical
    /// offset in the window.
    fn sampling(
        &self,
        placement: &SurfacePlacement,
        viewport: (f32, f32),
        scale: f32,
        origin: (f32, f32),
    ) -> Sampling {
        // The rects are in displayed space, so measure the texture as displayed.
        let tex_dims = turned_size(
            (self.tex_size[0] as u32, self.tex_size[1] as u32),
            self.turns,
        );
        // The footprint is measured in logical pixels, but the framebuffer is
        // physical, so divide by the scale factor to get texels per physical
        // pixel. Snap a near-1:1 footprint to a single exact tap so a view-res
        // copy shown at its baked size skips a redundant kernel pass.
        let raw = geometry::footprint(placement.dst, placement.src, tex_dims, viewport);
        let footprint = raw.map(|ratio| snap_footprint_to_unit(ratio / scale));
        // Snap the placement to whole physical pixels so a view-res demote lands
        // on the same grid as the full-res it replaces. A near-1:1 copy (a demote
        // at its baked size, or a 100%-zoom image) also snaps its source to texel
        // centers, so the single tap is a pixel-exact copy rather than a softening
        // sub-pixel resample (worst on text). A shrunk image takes the texel grid
        // of its view-res copy instead, or a zoomed-in view would shift by part of
        // a pixel when the copy replaces it.
        let (grid, align) = if near_one_to_one(footprint) {
            (tex_dims, true)
        } else {
            match self.view_res_size(viewport, scale) {
                Some(copy) => (copy, true),
                None => (tex_dims, false),
            }
        };
        let (dst, src) = snap_placement_to_pixels(
            placement.dst,
            placement.src,
            (grid.0 as f32, grid.1 as f32),
            (viewport.0 * scale, viewport.1 * scale),
            origin,
            align,
        );
        Sampling {
            dst,
            src,
            raw,
            footprint: texture_axes(footprint, self.turns),
        }
    }
}

/// How one draw samples its texture, on the physical pixel grid.
struct Sampling {
    /// Destination and source rects in displayed space.
    dst: [f32; 4],
    src: [f32; 4],
    /// Displayed texels per logical pixel, for the tile pyramid's own math.
    raw: [f32; 2],
    /// Texels per physical pixel along the texture's axes.
    footprint: [f32; 2],
}

impl std::fmt::Debug for ImagePrimitive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImagePrimitive")
            .field("original", &self.original)
            .finish()
    }
}

impl shader::Primitive for ImagePrimitive {
    type Pipeline = ImagePipeline;

    fn prepare(
        &self,
        pipeline: &mut ImagePipeline,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &shader::Viewport,
    ) {
        pipeline.record_scale_factor(self.window, viewport.scale_factor());
        // Resolve the placement against iced's real widget size now, so the geometry
        // matches the size actually being drawn into rather than the app's viewport
        // estimate, which lags a frame behind during a resize.
        let vp = (bounds.width, bounds.height);
        let placement = self.placement(vp);
        if placement.valid {
            let scale = viewport.scale_factor().max(1.0);
            // The widget's own offset rides in as the origin: the render pass
            // viewport sits at the unrounded physical bounds, so the chrome above
            // the image makes the framebuffer position fractional and the snap
            // must cancel it.
            let origin = (bounds.x * scale, bounds.y * scale);
            let Sampling {
                dst,
                src,
                raw,
                footprint,
            } = self.sampling(&placement, vp, scale, origin);
            // A dead ref is a texture the decay freed while this window kept
            // its stale frame state (a minimized window never redraws), so
            // draw nothing rather than pin or sample it.
            let texture = match self.texture.as_ref().map(Weak::upgrade) {
                Some(None) => {
                    pipeline.clear_tiles();
                    return;
                }
                Some(Some(t)) => Some(t),
                None => None,
            };
            // A tiled still resolves a per-tile draw list instead of one quad.
            // Its `tex_size` is the substrate, so the footprint above already
            // measures substrate texels per pixel.
            if let Some(set) = texture.as_ref().and_then(|t| t.tiles()) {
                pipeline.prepare_tiles(
                    queue,
                    self.window,
                    set,
                    dst,
                    src,
                    raw,
                    scale,
                    (bounds.width * scale, bounds.height * scale),
                    origin,
                    self.kernel,
                );
                return;
            }
            pipeline.clear_tiles();
            pipeline.write_uniforms(
                queue,
                0,
                dst,
                src,
                self.turns,
                footprint,
                self.tex_size,
                self.kernel,
            );
        } else {
            pipeline.clear_tiles();
        }
    }

    fn draw(&self, pipeline: &ImagePipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        if let Some(texture) = self.texture.as_ref().and_then(Weak::upgrade) {
            if texture.tiles().is_some() {
                pipeline.draw_tiles(render_pass, self.nearest);
            } else {
                pipeline.draw_resident(render_pass, &texture, self.nearest);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn primitive(tex: (u32, u32), turns: u8, zoom: f32) -> ImagePrimitive {
        ImagePrimitive {
            window: iced::window::Id::unique(),
            texture: None,
            original: turned_size(tex, turns),
            turns,
            zoom,
            pan: (0.0, 0.0),
            kernel: DownscaleKernel::default(),
            zoom_mode: ZoomMode::default(),
            manual_zoom: true,
            tex_size: [tex.0 as f32, tex.1 as f32],
            nearest: false,
        }
    }

    #[test]
    fn a_turned_copy_at_full_size_stays_on_the_texel_grid() {
        // Odd leftovers and a fractional origin put the raw placement off the grid.
        let (viewport, origin) = ((801.0, 601.0), (0.0, 30.5));
        for turns in 0..4 {
            let primitive = primitive((300, 201), turns, 1.0);
            let sampling =
                primitive.sampling(&primitive.placement(viewport), viewport, 1.0, origin);
            let (w, h) = primitive.original;
            // At or below 1.0 the shader takes its single exact tap.
            let exact = |ratio: f32| (0.999..=1.0).contains(&ratio);
            assert!(sampling.footprint.into_iter().all(exact), "{turns} turns");
            assert_eq!(sampling.src, [0.0, 0.0, 1.0, 1.0], "{turns} turns");
            let [x0, y0, x1, y1] = sampling.dst;
            let left = x0 * viewport.0 + origin.0;
            let top = y0 * viewport.1 + origin.1;
            assert!((left - left.round()).abs() < 1e-3, "{turns} turns: {left}");
            assert!((top - top.round()).abs() < 1e-3, "{turns} turns: {top}");
            assert!(((x1 - x0) * viewport.0 - w as f32).abs() < 1e-3);
            assert!(((y1 - y0) * viewport.1 - h as f32).abs() < 1e-3);
        }
    }

    #[test]
    fn a_turned_view_res_copy_is_as_exact_as_an_unturned_one() {
        let viewport = (1283.0, 717.0);
        for original in [(4000, 3000), (3000, 4000), (6016, 4016), (1999, 1501)] {
            for scale in [1.0, 1.25, 1.5, 2.0] {
                for turns in 0..4 {
                    let size = turned_size(original, turns);
                    let zoom = compute_zoom(
                        ZoomMode::ScaleToFit,
                        size.0,
                        size.1,
                        Size::new(viewport.0, viewport.1),
                    );
                    // The copy is baked from the unturned file at the turned view's zoom.
                    let copy = view_target(original, zoom, scale);
                    let primitive = ImagePrimitive {
                        original: size,
                        ..primitive(copy, turns, zoom)
                    };
                    let sampling = primitive.sampling(
                        &primitive.placement(viewport),
                        viewport,
                        scale,
                        (0.0, 30.5 * scale),
                    );
                    let case = format!("{original:?} at {scale}, {turns} turns");
                    let [x0, y0, x1, y1] = sampling.dst;
                    let drawn = (
                        ((x1 - x0) * viewport.0 * scale).round() as u32,
                        ((y1 - y0) * viewport.1 * scale).round() as u32,
                    );
                    assert_eq!(drawn, turned_size(copy, turns), "{case}");
                    assert_eq!(sampling.src, [0.0, 0.0, 1.0, 1.0], "{case}");
                    assert!(sampling.footprint.iter().all(|f| *f <= 1.0), "{case}");
                }
            }
        }
    }

    #[test]
    fn a_zoomed_in_still_never_shifts_when_its_copy_replaces_it() {
        let viewport = (1283.0, 717.0);
        let original = (6016, 4016);
        for scale in [1.0, 1.25, 1.5] {
            for turns in 0..4 {
                for zoom in [0.23, 0.31, 0.37, 0.45, 0.6] {
                    for step in 0..40 {
                        let place = |tex| {
                            let primitive = ImagePrimitive {
                                original: turned_size(original, turns),
                                pan: (step as f32 * 7.3 - 140.0, step as f32 * 3.7 - 70.0),
                                ..primitive(tex, turns, zoom)
                            };
                            let placement = primitive.placement(viewport);
                            primitive.sampling(&placement, viewport, scale, (0.0, 30.5 * scale))
                        };
                        let full = place(original);
                        let copy = place(view_target(original, zoom, scale));
                        let case = format!("{scale}x, {turns} turns, zoom {zoom}, step {step}");
                        assert_eq!(full.dst, copy.dst, "{case}");
                        assert_eq!(full.src, copy.src, "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_turned_footprint_follows_the_texture_axes() {
        // Twice as minified across the screen as down it.
        let placement = SurfacePlacement {
            valid: true,
            dst: [0.0, 0.0, 0.5, 1.0],
            src: [0.0, 0.0, 1.0, 1.0],
        };
        for (turns, footprint) in [(0, [8.0, 4.0]), (1, [4.0, 8.0]), (2, [8.0, 4.0])] {
            let tex = turned_size((1600, 1600), turns);
            let sampling =
                primitive(tex, turns, 1.0).sampling(&placement, (400.0, 400.0), 1.0, (0.0, 0.0));
            assert_eq!(sampling.footprint, footprint, "{turns} turns");
        }
    }
}
