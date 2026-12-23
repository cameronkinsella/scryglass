//! The iced shader widget glue: a `Program` that places the current frame
//! and a `Primitive` that hands the per-frame work to the pipeline. Zoom,
//! pan, and fit reuse the still-image display math, so video and stills
//! share one geometry and never diverge.

use std::sync::Arc;

use iced::widget::shader;
use iced::{Element, Length, Rectangle, Size, mouse, wgpu};

use super::pipeline::VideoPipeline;
use crate::app::Message;
use crate::app::viewer_math::compute_zoom;
use crate::config::ZoomMode;
use crate::ui::geometry::{
    self, SurfacePlacement, snap_footprint_to_unit, texture_axes, turned_size,
};
use crate::video::VideoFrame;

/// Build the video surface element for the current frame at the given zoom/pan.
/// `rotation` is the view's quarter turns clockwise, on top of the frame's own.
/// `high_quality` selects the factor-aware downscale for a minified frame.
/// Fills the image area like the still-image widget does.
#[allow(clippy::too_many_arguments)]
pub fn view(
    frame: Arc<VideoFrame>,
    session: u64,
    rotation: u8,
    zoom: f32,
    pan: (f32, f32),
    pixelated: bool,
    high_quality: bool,
    zoom_mode: ZoomMode,
    manual_zoom: bool,
) -> Element<'static, Message> {
    shader::Shader::new(VideoSurface {
        turns: (frame.rotation + rotation) % 4,
        frame,
        session,
        zoom,
        pan,
        pixelated,
        zoom_mode,
        manual_zoom,
        high_quality,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// The shader program: holds the frame to show and the zoom state that
/// places it. The placement itself is resolved at draw time from iced's
/// real widget size, like the still surface, so a live resize never draws
/// a frame-stale geometry.
struct VideoSurface {
    frame: Arc<VideoFrame>,
    /// The session the frame belongs to, keying its plane textures so two
    /// windows playing at once never fight over one texture slot.
    session: u64,
    /// Quarter turns clockwise from the encoded frame to the displayed one.
    turns: u8,
    zoom: f32,
    pan: (f32, f32),
    pixelated: bool,
    zoom_mode: ZoomMode,
    manual_zoom: bool,
    high_quality: bool,
}

impl<T> shader::Program<T> for VideoSurface {
    type State = ();
    type Primitive = VideoPrimitive;

    fn draw(
        &self,
        _state: &Self::State,
        _cursor: mouse::Cursor,
        _bounds: Rectangle,
    ) -> VideoPrimitive {
        VideoPrimitive {
            frame: self.frame.clone(),
            session: self.session,
            turns: self.turns,
            zoom: self.zoom,
            pan: self.pan,
            zoom_mode: self.zoom_mode,
            manual_zoom: self.manual_zoom,
            high_quality: self.high_quality,
            pixelated: self.pixelated,
        }
    }
}

/// A single frame's worth of work handed to the renderer.
pub struct VideoPrimitive {
    frame: Arc<VideoFrame>,
    session: u64,
    turns: u8,
    zoom: f32,
    pan: (f32, f32),
    zoom_mode: ZoomMode,
    manual_zoom: bool,
    high_quality: bool,
    pixelated: bool,
}

impl VideoPrimitive {
    /// The frame's size as displayed, after its turns.
    fn displayed_size(&self) -> (u32, u32) {
        turned_size((self.frame.width, self.frame.height), self.turns)
    }

    /// The zoom the frame actually draws at in `viewport`: the manual zoom,
    /// or the fit recomputed from the render-time size, like the placement.
    fn resolved_zoom(&self, viewport: (f32, f32)) -> f32 {
        if self.manual_zoom {
            self.zoom
        } else {
            let (width, height) = self.displayed_size();
            compute_zoom(
                self.zoom_mode,
                width,
                height,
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
            self.displayed_size(),
        )
    }

    /// Downscale ratio along the texture's axes for the frame placed in the real
    /// widget area, taken to physical pixels by the scale factor (matching the
    /// still shader). A near-1:1 frame snaps to a single tap, so 1:1 playback
    /// pays no kernel.
    fn footprint(
        &self,
        placement: &SurfacePlacement,
        viewport: (f32, f32),
        scale_factor: f32,
    ) -> [f32; 2] {
        let raw = geometry::footprint(
            placement.dst,
            placement.src,
            self.displayed_size(),
            viewport,
        );
        let scale = scale_factor.max(1.0);
        let displayed = raw.map(|ratio| snap_footprint_to_unit(ratio / scale));
        // The shader steps its taps along the texture's axes.
        texture_axes(displayed, self.turns)
    }
}

impl std::fmt::Debug for VideoPrimitive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoPrimitive")
            .field("frame_id", &self.frame.id)
            .finish()
    }
}

impl shader::Primitive for VideoPrimitive {
    type Pipeline = VideoPipeline;

    fn prepare(
        &self,
        pipeline: &mut VideoPipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &shader::Viewport,
    ) {
        // Resolve the placement against iced's real widget size now, so the
        // geometry matches the size actually drawn into rather than the app's
        // viewport estimate, which lags a frame behind during a resize.
        let vp = (bounds.width, bounds.height);
        let placement = self.placement(vp);
        if placement.valid {
            let footprint = self.footprint(&placement, vp, viewport.scale_factor());
            // Nearest sampling keys off the zoom the frame actually draws at,
            // resolved from the same render-time bounds as the placement. The
            // update-side estimate lags during a live resize and could pick
            // the wrong sampler for a fit zoom straddling 1.0. Stored on the
            // pipeline (prepare cannot reach draw through the primitive).
            let nearest = self.pixelated && self.resolved_zoom(vp) > 1.0;
            pipeline.prepare(
                device,
                queue,
                self.session,
                &self.frame,
                placement.dst,
                placement.src,
                footprint,
                self.turns,
                nearest,
            );
        }
    }

    fn draw(&self, pipeline: &VideoPipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        if self.frame.width > 0 && self.frame.height > 0 && self.zoom > 0.0 {
            pipeline.draw(render_pass, self.session, self.high_quality);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::video::{YuvFormat, YuvMatrix, YuvRange};

    fn primitive(turns: u8) -> VideoPrimitive {
        VideoPrimitive {
            frame: Arc::new(VideoFrame {
                id: 0,
                width: 1600,
                height: 800,
                chroma_width: 800,
                chroma_height: 400,
                format: YuvFormat::I420,
                y: vec![],
                u: vec![],
                v: vec![],
                matrix: YuvMatrix::Bt709,
                range: YuvRange::Limited,
                rotation: 0,
                timestamp: Duration::ZERO,
            }),
            session: 1,
            turns,
            zoom: 1.0,
            pan: (0.0, 0.0),
            zoom_mode: ZoomMode::ScaleToFit,
            manual_zoom: false,
            high_quality: true,
            pixelated: false,
        }
    }

    #[test]
    fn a_turned_frame_fits_by_its_displayed_shape() {
        let viewport = (800.0, 800.0);
        for (rotation, dst) in [
            (0, [0.0, 0.25, 1.0, 0.75]),
            (1, [0.25, 0.0, 0.75, 1.0]),
            (2, [0.0, 0.25, 1.0, 0.75]),
            (3, [0.25, 0.0, 0.75, 1.0]),
        ] {
            let placement = primitive(rotation).placement(viewport);
            assert_eq!(placement.dst, dst, "rotation {rotation}");
            assert_eq!(placement.src, [0.0, 0.0, 1.0, 1.0]);
        }
    }

    #[test]
    fn the_footprint_follows_the_texture_axes() {
        // An uneven placement: twice as minified across as down.
        let placement = SurfacePlacement {
            valid: true,
            dst: [0.0, 0.0, 0.5, 1.0],
            src: [0.0, 0.0, 1.0, 1.0],
        };
        let footprint =
            |rotation, scale| primitive(rotation).footprint(&placement, (400.0, 400.0), scale);
        assert_eq!(footprint(0, 1.0), [8.0, 2.0]);
        assert_eq!(footprint(2, 1.0), [8.0, 2.0]);
        // Displayed 800x1600, so 4 across and 4 down on screen.
        assert_eq!(footprint(1, 1.0), [4.0, 4.0]);
        assert_eq!(footprint(1, 2.0), [2.0, 2.0]);

        let narrow = SurfacePlacement {
            dst: [0.0, 0.0, 0.25, 1.0],
            ..placement
        };
        // 8 across the screen is 8 down the texture.
        assert_eq!(
            primitive(1).footprint(&narrow, (400.0, 400.0), 1.0),
            [4.0, 8.0]
        );
    }
}
