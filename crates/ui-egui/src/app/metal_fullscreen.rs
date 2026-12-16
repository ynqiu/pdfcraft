//! Metal presentation while selecting text in a window and when entering native fullscreen.

use eframe::wgpu::PresentMode;

/// Called by the PDF and transcript widgets after they actually extend a text selection.
#[cfg(target_os = "macos")]
pub(crate) fn note_text_drag(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("pdfcraft-text-drag"), true));
}

#[derive(Default)]
pub(crate) struct MetalFullscreen {
    fullscreen: bool,
    raised_latency: bool,
    restore_mode: Option<PresentMode>,
}

impl MetalFullscreen {
    #[cfg(target_os = "macos")]
    pub(super) fn apply(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let (fullscreen, held, pressed) = ctx.input(|i| {
            (
                i.viewport().fullscreen.unwrap_or(self.fullscreen),
                i.focused && i.pointer.primary_down(),
                i.pointer.button_pressed(egui::PointerButton::Primary),
            )
        });
        let started = ctx.data_mut(|data| data.remove_temp::<bool>(egui::Id::unique("pdfcraft-text-drag")).unwrap_or(false));
        // Keep the mode between input events while held, including a stationary drag near the page edge.
        let dragging = held && !fullscreen && (started || (self.restore_mode.is_some() && !pressed));
        if self.fullscreen == fullscreen && dragging == self.restore_mode.is_some() {
            return;
        }
        let Some(mut surface) = frame.wgpu_surface_config() else { return };
        let metal = frame.wgpu_render_state().is_some_and(|state| state.adapter.get_info().backend == eframe::wgpu::Backend::Metal);
        let depth = self.next_latency(Some(fullscreen), surface.desired_maximum_frame_latency, || metal);
        let mode = self.drag_mode(dragging, surface.present_mode, metal);
        if let Some(depth) = depth {
            surface.desired_maximum_frame_latency = Some(depth);
        }
        if let Some(mode) = mode {
            surface.present_mode = mode;
        }
        if depth.is_some() || mode.is_some() {
            frame.set_wgpu_surface_config(surface);
        }
    }

    fn drag_mode(&mut self, dragging: bool, current: PresentMode, metal: bool) -> Option<PresentMode> {
        if dragging {
            if !metal || self.restore_mode.is_some() || current != PresentMode::AutoVsync {
                return None;
            }
            // Let the compositor take a fresh selection endpoint without waiting for another display
            // refresh. AutoNoVsync lets wgpu fall back when immediate presentation is unavailable.
            self.restore_mode = Some(current);
            Some(PresentMode::AutoNoVsync)
        } else {
            self.restore_mode.take().filter(|_| current == PresentMode::AutoNoVsync)
        }
    }

    fn next_latency(&mut self, fullscreen: Option<bool>, latency: Option<u32>, is_metal: impl FnOnce() -> bool) -> Option<u32> {
        let fullscreen = fullscreen?;
        if self.fullscreen == fullscreen {
            return None;
        }
        self.fullscreen = fullscreen;
        if fullscreen {
            // With two CAMetalLayer drawables, nextDrawable can wait for the compositor
            // to return the previous frame. Allow a third while in native fullscreen.
            self.raised_latency = latency == Some(1) && is_metal();
            self.raised_latency.then_some(2)
        } else {
            (std::mem::take(&mut self.raised_latency) && latency == Some(2)).then_some(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windowed_text_drag_restores_the_original_presentation_mode() {
        let mut state = MetalFullscreen::default();
        assert_eq!(state.drag_mode(true, PresentMode::AutoVsync, false), None);
        assert_eq!(state.drag_mode(true, PresentMode::Fifo, true), None);
        assert_eq!(state.drag_mode(true, PresentMode::AutoVsync, true), Some(PresentMode::AutoNoVsync));
        assert_eq!(state.drag_mode(true, PresentMode::AutoNoVsync, true), None);
        assert_eq!(state.drag_mode(false, PresentMode::AutoNoVsync, true), Some(PresentMode::AutoVsync));
        assert_eq!(state.drag_mode(false, PresentMode::AutoVsync, true), None);
        state.drag_mode(true, PresentMode::AutoVsync, true);
        assert_eq!(state.drag_mode(false, PresentMode::Fifo, true), None, "respect an external mode change");
    }

    #[test]
    fn native_fullscreen_uses_a_third_metal_drawable_then_restores_windowed_latency() {
        let mut state = MetalFullscreen::default();
        assert_eq!(state.next_latency(Some(false), Some(1), || true), None);
        assert_eq!(state.next_latency(Some(true), Some(1), || true), Some(2));
        assert_eq!(state.next_latency(None, Some(2), || true), None);
        assert_eq!(state.next_latency(Some(true), Some(2), || true), None);
        assert_eq!(state.next_latency(Some(false), Some(2), || true), Some(1));
        for (latency, metal) in [(Some(2), true), (None, true), (Some(1), false)] {
            assert_eq!(state.next_latency(Some(true), latency, || metal), None);
            assert_eq!(state.next_latency(Some(false), latency, || metal), None);
        }
    }
}
