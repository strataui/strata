use super::*;
use strata_layout::Rect;
use strata_style::{BorderRadius, Color, FontWeight, TextAlign};

fn build_multiline_textarea_list(scroll_y: f32, caret_line: Option<usize>) -> DisplayList {
    let mut list = DisplayList::new();
    let box_rect = Rect::new(16.0, 16.0, 260.0, 180.0);
    list.push(DrawCommand::DrawRect {
        bounds: box_rect,
        color: Color::rgba(20, 22, 28, 255),
    });
    list.push(DrawCommand::PushClip {
        bounds: box_rect,
        radius: BorderRadius::all(0.0),
    });
    let text = (1..=16)
        .map(|i| format!("Line {:02}: telemetry payload alpha beta", i))
        .collect::<Vec<_>>()
        .join("\n");
    list.push(DrawCommand::DrawText {
        origin: (20.0, 20.0 - scroll_y),
        bounds_width: Some(252.0),
        bounds_height: None,
        text_align: TextAlign::Left,
        text,
        font_size: 13.0,
        line_height: 1.5,
        font_weight: FontWeight::Normal,
        color: Color::rgba(235, 240, 245, 255),
        is_monospace: true,
        font_family: strata_primitives::AtomId(0),
    });
    if let Some(line_idx) = caret_line {
        let line_step =
            strata_render::compositor::effective_draw_text_line_height(13.0, 1.5);
        list.push(DrawCommand::DrawRect {
            bounds: Rect::new(
                24.0,
                20.0 + line_idx as f32 * line_step - scroll_y,
                2.0,
                18.0,
            ),
            color: Color::rgba(59, 130, 246, 255),
        });
    }
    list.push(DrawCommand::PopClip);
    list
}

#[test]
fn dirty_tile_incremental_repaint_preserves_multiline_text_on_lower_caret_and_scroll() {
    let w: u32 = 320;
    let h: u32 = 256;
    let cols = (w as usize).div_ceil(OVERLAY_TILE_PX);
    let rows = (h as usize).div_ceil(OVERLAY_TILE_PX);
    let total_tiles = cols * rows;

    // Frame 1: Full initial render of multiline textarea with no caret.
    let list_f1 = build_multiline_textarea_list(0.0, None);
    let mut prev_hashes = Vec::new();
    compute_overlay_tile_hashes(&list_f1, w, h, false, None, cols, rows, &mut prev_hashes);

    let mut cached_surf =
        cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)
            .expect("create cached surface");
    {
        let cr = cairo::Context::new(&cached_surf).expect("cairo ctx");
        cr.set_font_options(&super::super::parity_font_options());
        cr.set_source_rgb(0.035, 0.035, 0.043);
        let _ = cr.paint();
        super::super::render_display_list_to_cairo_impl(&cr, &list_f1, true);
    }
    cached_surf.flush();

    // Frame 2: Caret blinks on line 6 (~y=137, in tile row 2 — does NOT touch tile row 0!).
    let list_f2 = build_multiline_textarea_list(0.0, Some(6));
    let mut next_hashes = Vec::new();
    compute_overlay_tile_hashes(&list_f2, w, h, false, None, cols, rows, &mut next_hashes);
    let mut dirty_bits = vec![0u64; total_tiles.div_ceil(64)];
    let mut dirty_rects: Vec<(u32, u32, u32, u32)> = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            if next_hashes[idx] != prev_hashes[idx] {
                dirty_bits[idx >> 6] |= 1u64 << (idx & 63);
                let rx = (c * OVERLAY_TILE_PX) as u32;
                let ry = (r * OVERLAY_TILE_PX) as u32;
                let rw = OVERLAY_TILE_PX as u32;
                let rh = OVERLAY_TILE_PX as u32;
                if let Some(prev) = dirty_rects.last_mut() {
                    if prev.0 == rx && prev.2 == rw && prev.1 + prev.3 == ry {
                        prev.3 += rh;
                        continue;
                    }
                }
                dirty_rects.push((rx, ry, rw, rh));
            }
        }
    }
    assert!(
        !dirty_rects.is_empty(),
        "caret on line 6 must dirty lower tile(s)"
    );
    assert!(
        dirty_rects.len() < total_tiles,
        "caret blink should stay incremental, not repaint all tiles"
    );
    {
        let cr = cairo::Context::new(&cached_surf).expect("cairo ctx");
        cr.set_font_options(&super::super::parity_font_options());
        for &(rx, ry, rw, rh) in &dirty_rects {
            cr.rectangle(rx as f64, ry as f64, rw as f64, rh as f64);
        }
        cr.clip();
        cr.set_operator(cairo::Operator::Source);
        cr.set_source_rgb(0.035, 0.035, 0.043);
        let _ = cr.paint();
        cr.set_operator(cairo::Operator::Over);
        super::super::render_display_list_to_cairo_with_dirty_tiles(
            &cr,
            &list_f2,
            true,
            Some((&dirty_bits, cols, rows)),
        );
    }
    cached_surf.flush();

    // Compare incremental cached surface pixel-for-pixel against a fresh full render.
    let mut ref_surf =
        cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)
            .expect("create ref surface");
    {
        let cr = cairo::Context::new(&ref_surf).expect("cairo ctx");
        cr.set_font_options(&super::super::parity_font_options());
        cr.set_source_rgb(0.035, 0.035, 0.043);
        let _ = cr.paint();
        super::super::render_display_list_to_cairo_impl(&cr, &list_f2, true);
    }
    ref_surf.flush();

    let cached_bytes = cached_surf.data().expect("cached data");
    let ref_bytes = ref_surf.data().expect("ref data");
    let mut diff_pixels = 0usize;
    let mut samples = Vec::new();
    for y in 0..h as usize {
        for x in 0..w as usize {
            let off = (y * w as usize + x) * 4;
            let a = &cached_bytes[off..off + 4];
            let b = &ref_bytes[off..off + 4];
            if a != b {
                diff_pixels += 1;
                if samples.len() < 8 {
                    samples.push((
                        x,
                        y,
                        [a[0], a[1], a[2], a[3]],
                        [b[0], b[1], b[2], b[3]],
                    ));
                }
            }
        }
    }
    assert_eq!(
        diff_pixels, 0,
        "incremental 64x64 dirty-tile repaint on lower line must match full render (diff_pixels={}, dirty_rects={:?}, samples={:?})",
        diff_pixels, dirty_rects, samples
    );

    // Frame 3: Scrolled past scroll_y = 90px (well beyond old 35.5px single-line height).
    let list_f3 = build_multiline_textarea_list(90.0, Some(8));
    let mut scrolled_surf =
        cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)
            .expect("create scrolled surface");
    {
        let cr = cairo::Context::new(&scrolled_surf).expect("cairo ctx");
        cr.set_font_options(&super::super::parity_font_options());
        cr.set_source_rgb(0.035, 0.035, 0.043);
        let _ = cr.paint();
        super::super::render_display_list_to_cairo_impl(&cr, &list_f3, true);
    }
    scrolled_surf.flush();
    let scrolled_bytes = scrolled_surf.data().expect("scrolled data");
    let mut bright_text_pixels = 0usize;
    for y in 24..180 {
        for x in 24..260 {
            let off = (y * w as usize + x) * 4;
            let b = scrolled_bytes[off];
            let g = scrolled_bytes[off + 1];
            let r = scrolled_bytes[off + 2];
            if r > 140 && g > 140 && b > 140 {
                bright_text_pixels += 1;
            }
        }
    }
    assert!(
        bright_text_pixels > 200,
        "multiline DrawText scrolled past 90px must NOT be culled (bright_text_pixels={})",
        bright_text_pixels
    );
}

#[test]
fn pango_draw_text_respects_line_height_spacing() {
    let render_for_lh = |lh: f32| -> usize {
        let mut list = DisplayList::new();
        list.push(DrawCommand::DrawText {
            origin: (10.0, 10.0),
            bounds_width: Some(240.0),
            bounds_height: None,
            text_align: TextAlign::Left,
            text: "AAAA\n\n\n\n\nBBBB".to_string(),
            font_size: 13.0,
            line_height: lh,
            font_weight: FontWeight::Normal,
            color: Color::rgba(255, 255, 255, 255),
            is_monospace: true,
            font_family: strata_primitives::AtomId(0),
        });
        let mut surf = cairo::ImageSurface::create(cairo::Format::ARgb32, 260, 260)
            .expect("create surf");
        {
            let cr = cairo::Context::new(&surf).expect("ctx");
            cr.set_font_options(&super::super::parity_font_options());
            cr.set_source_rgb(0.0, 0.0, 0.0);
            let _ = cr.paint();
            super::super::render_display_list_to_cairo_impl(&cr, &list, false);
        }
        surf.flush();
        let data = surf.data().expect("data");
        let mut max_lit_y = 0usize;
        for y in 0..260usize {
            for x in 0..260usize {
                let off = (y * 260 + x) * 4;
                if data[off + 2] > 120 {
                    max_lit_y = max_lit_y.max(y);
                }
            }
        }
        max_lit_y
    };

    let y_tight = render_for_lh(1.2);
    let y_loose = render_for_lh(2.2);
    // Across 5 line steps, (2.2 - 1.2) * 13px * 5 = +65px vertical delta.
    let delta = y_loose as isize - y_tight as isize;
    assert!(
        (50..=80).contains(&delta),
        "Pango DrawText must apply line_height spacing (y_tight={}, y_loose={}, delta={})",
        y_tight,
        y_loose,
        delta
    );
}
