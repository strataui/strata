use super::{
    parity_font_options, render_display_list_to_cairo, DisplayList,
};
#[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
use super::gtk_gpu_x11;

/// Renders a DisplayList into an in-memory Cairo ImageSurface and saves it as a PNG file.
pub fn render_to_png(
    display_list: &DisplayList,
    width: i32,
    height: i32,
    path: &str,
) -> Result<(), String> {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)
        .map_err(|e| format!("Failed to create Cairo image surface: {:?}", e))?;
    let cr = cairo::Context::new(&surface)
        .map_err(|e| format!("Failed to create Cairo context: {:?}", e))?;

    // Match the measurement context and the harness Chromium font flags.
    cr.set_font_options(&parity_font_options());

    // Fill background black
    cr.set_source_rgb(0.035, 0.035, 0.043);
    let _ = cr.paint();

    render_display_list_to_cairo(&cr, display_list);

    let mut file =
        std::fs::File::create(path).map_err(|e| format!("Failed to create output file: {}", e))?;
    surface
        .write_to_png(&mut file)
        .map_err(|e| format!("Failed to write PNG: {:?}", e))?;

    Ok(())
}

/// Renders a DisplayList into an owned Cairo ARGB32 pixel buffer on the UI thread so PNG
/// compression and base64 encoding can execute off-thread without stalling frame presentation.
pub fn render_to_captured_buffer(
    display_list: &DisplayList,
    width: i32,
    height: i32,
    cursor_overlay: crate::CursorOverlay<'_>,
) -> Result<crate::CapturedSurfaceBuffer, String> {
    if width <= 0 || height <= 0 {
        return Err("Dimensions must be positive to capture screenshot".to_string());
    }
    #[cfg(all(feature = "wgpu-backend", feature = "xlib"))]
    if let Some(res) =
        gtk_gpu_x11::try_capture_from_cached_overlay(display_list, width, height, cursor_overlay)
    {
        return res;
    }
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)
        .map_err(|e| format!("Failed to create Cairo image surface: {:?}", e))?;
    {
        let cr = cairo::Context::new(&surface)
            .map_err(|e| format!("Failed to create Cairo context: {:?}", e))?;

        cr.set_font_options(&parity_font_options());

        cr.set_source_rgb(0.035, 0.035, 0.043);
        let _ = cr.paint();

        render_display_list_to_cairo(&cr, display_list);

        #[cfg(feature = "mcp")]
        if let Some((cursor_state, theme)) = cursor_overlay {
            if cursor_state.fade_opacity > 0.001 {
                theme.render_cairo(
                    &cr,
                    cursor_state.cursor_icon,
                    cursor_state.current_x,
                    cursor_state.current_y,
                    cursor_state.fade_opacity,
                    cursor_state.is_down,
                );
            }
        }
        #[cfg(not(feature = "mcp"))]
        let _ = cursor_overlay;
    }
    surface.flush();
    let stride = surface.stride();
    let pixels = surface
        .data()
        .map_err(|e| format!("Failed to borrow captured Cairo surface data: {:?}", e))?
        .to_vec();
    Ok(crate::CapturedSurfaceBuffer {
        width: width as u32,
        height: height as u32,
        stride,
        pixels,
        is_cairo_argb32: true,
    })
}

/// Renders a DisplayList into an in-memory Cairo ImageSurface and returns raw PNG bytes.
/// Optionally composites an emulated MCP cursor with authentic Yaru theme bitmaps.
pub fn render_to_png_bytes(
    display_list: &DisplayList,
    width: i32,
    height: i32,
    cursor_overlay: crate::CursorOverlay<'_>,
) -> Result<Vec<u8>, String> {
    render_to_captured_buffer(display_list, width, height, cursor_overlay)?.encode_png_bytes()
}
