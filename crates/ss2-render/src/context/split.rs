//! The world drawn into a render target instead of the frame (T11-020): two views of one scene side by side, or
//! any picture of the world a 2D frame is to place itself.

use ss2_render_api::Camera;
use ss2_ui::Color;

use super::{RenderError, Renderer};
use crate::ui_frame::ImageHandle;

impl Renderer {
    /// Draw the world as `camera` sees it (and the view model, bloom and the rest of
    /// [`Renderer::render_world`]) into the render target `target`, at the target's size, and submit it.
    ///
    /// What the world was sent before this call is what the picture shows, so the caller may change the world and
    /// draw the next target. Draw the targets with a [`crate::UiFrame`] over opaque black: they are blended as
    /// premultiplied alpha, and whatever alpha the world wrote would let another colour through. Unlike
    /// [`Renderer::render_to_target`] nothing is kept to redraw it after the device is rebuilt.
    ///
    /// # Errors
    /// When `target` is not a render target or the device is lost.
    pub fn render_world_to_target(
        &mut self,
        target: ImageHandle,
        camera: &Camera,
        clear: Color,
    ) -> Result<(), RenderError> {
        self.check_device()?;
        let found = self
            .images
            .get(target)
            .filter(|entry| entry.is_target())
            .and_then(|entry| Some((entry.size, entry.gpu.as_ref()?.texture.clone())));
        let Some((size, texture)) = found else {
            return Err(RenderError::Image(format!(
                "image {} is not a render target",
                target.id()
            )));
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("world into a target"),
            });
        self.encode_world(&mut encoder, &view, size, Some(camera), clear);
        self.queue.submit(Some(encoder.finish()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use ss2_render_api::Camera;
    use ss2_ui::Color;

    use crate::gpu::gpu_test_guard;
    use crate::{RenderError, Renderer};

    #[test]
    fn a_world_drawn_into_a_target_is_the_world_drawn_into_the_frame() {
        let _guard = gpu_test_guard();
        let mut r = match Renderer::new_offscreen((32, 24)) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("renderer creation failed: {e}"),
        };
        let sky = Color([0.2, 0.4, 0.6, 1.0]);
        let direct = r
            .render_world_to_image(&Camera::default(), None, sky)
            .unwrap();
        let target = r.create_render_target(32, 24).unwrap();
        r.render_world_to_target(target, &Camera::default(), sky)
            .unwrap();
        assert_eq!(r.read_image(target).unwrap(), direct);
        let gone = r.create_render_target(4, 4).unwrap();
        r.destroy_image(gone);
        assert!(
            r.render_world_to_target(gone, &Camera::default(), sky)
                .is_err()
        );
    }
}
