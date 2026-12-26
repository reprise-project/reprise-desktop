//! A `GlesRenderer` with no output, on an EGL device: for tests and tools
//! that render glass offscreen.

use std::sync::OnceLock;

use smithay::backend::egl::{EGLContext, EGLDevice, EGLDisplay};
use smithay::backend::renderer::gles::GlesRenderer;

/// On the first hardware EGL device, or on Mesa's software device when `LIBGL_ALWAYS_SOFTWARE` is
/// set or no other is found.
pub fn renderer() -> GlesRenderer {
    if let Ok(group) = std::env::var("NEXTEST_TEST_GROUP") {
        assert_eq!(group, "headless-gl", "see this test group in .config/nextest.toml");
    }
    let context = EGLContext::new(display()).expect("an EGL context on the headless display");
    // SAFETY: the context was just made and is used by this renderer only.
    unsafe { GlesRenderer::new(context) }.expect("a GLES renderer on the headless display")
}

/// The process's one headless display, made on first use and never dropped,
/// so each later renderer skips device enumeration and EGL initialisation.
fn display() -> &'static EGLDisplay {
    const NEEDED: &str = "an EGL device; the tests need Mesa, see docs/install.md";
    static DISPLAY: OnceLock<EGLDisplay> = OnceLock::new();
    DISPLAY.get_or_init(|| {
        let software =
            std::env::var_os("LIBGL_ALWAYS_SOFTWARE").is_some_and(|v| v != "0" && !v.is_empty());
        let devices: Vec<EGLDevice> = EGLDevice::enumerate().expect(NEEDED).collect();
        let device = devices
            .iter()
            .find(|d| d.is_software() == software)
            .or_else(|| devices.first())
            .cloned()
            .expect(NEEDED);
        // SAFETY: the device stays valid for the display's life (EGL owns
        // it), and the display is the only one made from it here.
        unsafe { EGLDisplay::new(device) }.expect("an EGL display")
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    #[test]
    fn the_display_outlives_every_renderer_made_on_it() {
        let renderer = super::renderer();
        let display = Arc::downgrade(&renderer.egl_context().display().get_display_handle());
        drop(renderer);
        assert!(display.upgrade().is_some(), "the display is still up with no renderer on it");
        let again = super::renderer();
        assert!(
            Arc::ptr_eq(
                &display.upgrade().unwrap(),
                &again.egl_context().display().get_display_handle()
            ),
            "the second renderer is on the same display"
        );
    }
}
