mod blur_scratch_buffer_tests {
    use super::super::image::decode_png_to_rgba;
    use super::super::FrameBuffer;
    use crate::compositor::{DisplayList, DrawCommand};
    use strata_layout::Rect;
    use strata_style::types::Color;
    use strata_style::effects::{BackdropFilter, FilterOp};
    use strata_style::types::BorderRadius;

    #[test]
    fn backdrop_and_filter_blur_reuse_scratch_buffers_and_ignore_them_in_eq() {
        let make_pattern = || {
            let mut fb = FrameBuffer::new(48, 36);
            fb.clear(Color::rgb(10, 20, 40));
            fb.clear_rect(Rect::new(16.0, 10.0, 16.0, 16.0), Color::rgb(255, 255, 255));
            fb
        };

        let mut fb = make_pattern();
        let clean = make_pattern();
        assert_eq!(fb, clean);

        let filter = BackdropFilter::new(vec![FilterOp::Blur(4.0)]);
        fb.apply_backdrop_filter(
            Rect::new(10.0, 6.0, 28.0, 24.0),
            BorderRadius::all(4.0),
            &filter,
            None,
        );
        let cap_after_first = fb.blur_scratch_capacities();
        assert!(cap_after_first.0 > 0);
        assert!(cap_after_first.1 > 0);
        assert!(cap_after_first.2 > 0);

        // Edge pixel just outside the white square should have gained brightness from blur.
        let edge_idx = (10 * fb.width + 15) * 4;
        assert!(
            fb.pixels[edge_idx] > 10,
            "expected backdrop blur to bleed white edge, got {}",
            fb.pixels[edge_idx]
        );

        // Repeat with same/smaller region: zero reallocation on all 3 scratch buffers.
        fb.apply_backdrop_filter(
            Rect::new(12.0, 8.0, 20.0, 18.0),
            BorderRadius::all(2.0),
            &filter,
            None,
        );
        assert_eq!(fb.blur_scratch_capacities(), cap_after_first);

        fb.apply_filter(Rect::new(12.0, 8.0, 20.0, 18.0), &filter);
        assert_eq!(fb.blur_scratch_capacities(), cap_after_first);

        // PartialEq must ignore scratch buffer allocations/contents.
        let mut fb_a = make_pattern();
        fb_a.apply_filter(Rect::new(10.0, 6.0, 28.0, 24.0), &filter);
        let mut fb_b = make_pattern();
        fb_b.apply_filter(Rect::new(10.0, 6.0, 28.0, 24.0), &filter);
        fb_b.blur_work.reserve(1024);
        assert_eq!(fb_a, fb_b);
    }

    #[test]
    fn dirty_rect_backdrop_blur_leaves_outside_untouched_and_supports_large_radius() {
        let mut fb = FrameBuffer::new(160, 120);
        fb.clear(Color::rgb(15, 25, 45));
        fb.clear_rect(Rect::new(40.0, 20.0, 40.0, 40.0), Color::rgb(255, 255, 255));
        let before = fb.pixels.clone();

        let filter = BackdropFilter::new(vec![FilterOp::Blur(24.0)]);
        let dirty = Rect::new(30.0, 18.0, 24.0, 20.0);
        fb.apply_backdrop_filter(
            Rect::new(0.0, 0.0, 160.0, 120.0),
            BorderRadius::all(0.0),
            &filter,
            Some(dirty),
        );

        // Inside dirty rect near the white edge must be blurred.
        let inside_idx = (25 * fb.width + 38) * 4;
        assert!(fb.pixels[inside_idx] > 20, "expected blur inside dirty rect");

        // Strictly outside dirty rect must remain byte-for-byte identical.
        let outside_idx = (100 * fb.width + 120) * 4;
        assert_eq!(&fb.pixels[outside_idx..outside_idx + 4], &before[outside_idx..outside_idx + 4]);
    }

    #[test]
    fn svg_path_mask_cache_reuses_mask_with_identical_pixels() {
        let path = "M 2 2 L 22 2 L 22 22 L 2 22 Z";
        let bounds = Rect::new(10.0, 10.0, 24.0, 24.0);
        let mut fb = FrameBuffer::new(80, 60);
        assert_eq!(fb.svg_mask_cache_len(), 0);
        fb.draw_svg_path_with_gradients(
            bounds,
            path,
            Some(Color::rgb(0, 255, 128)),
            Some(Color::rgb(40, 120, 240)),
            None,
            None,
            2.0,
            strata_layout::StrokeLineCap::Round,
            strata_layout::StrokeLineJoin::Round,
            &[],
            strata_layout::FillRule::NonZero,
            (24.0, 24.0),
            None,
        );
        let cached = fb.svg_mask_cache_len();
        assert!(cached >= 2, "expected fill+stroke masks cached, got {cached}");
        let px_first = fb.pixels.clone();

        fb.clear(Color::rgba(0, 0, 0, 0));
        fb.draw_svg_path_with_gradients(
            bounds,
            path,
            Some(Color::rgb(0, 255, 128)),
            Some(Color::rgb(40, 120, 240)),
            None,
            None,
            2.0,
            strata_layout::StrokeLineCap::Round,
            strata_layout::StrokeLineJoin::Round,
            &[],
            strata_layout::FillRule::NonZero,
            (24.0, 24.0),
            None,
        );
        assert_eq!(fb.svg_mask_cache_len(), cached);
        assert_eq!(fb.pixels, px_first);
    }

    #[test]
    fn dirty_rect_push_opacity_matches_full_frame_inside_damage_and_preserves_outside() {
        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(0.0, 0.0, 120.0, 80.0),
            color: Color::rgb(20, 40, 80),
        });
        dl.push(DrawCommand::PushClip {
            bounds: Rect::new(10.0, 10.0, 80.0, 50.0),
            radius: strata_style::types::BorderRadius::default(),
        });
        dl.push(DrawCommand::PushOpacity { alpha: 0.5 });
        dl.push(DrawCommand::DrawRect {
            bounds: Rect::new(15.0, 15.0, 70.0, 40.0),
            color: Color::rgb(240, 80, 40),
        });
        dl.push(DrawCommand::PopOpacity);
        dl.push(DrawCommand::PopClip);

        let mut full = FrameBuffer::new(120, 80);
        full.execute_display_list(&dl);

        let mut damaged = FrameBuffer::new(120, 80);
        damaged.clear(Color::rgb(0, 255, 0));
        let before = damaged.pixels.clone();
        let dirty = Rect::new(20.0, 20.0, 30.0, 20.0);
        damaged.execute_display_list_damaged(&dl, dirty);

        for y in 20..40 {
            for x in 20..50 {
                let i = (y * 120 + x) * 4;
                assert_eq!(&damaged.pixels[i..i + 4], &full.pixels[i..i + 4], "mismatch at ({x},{y})");
            }
        }
        let out_i = (5 * 120 + 5) * 4;
        assert_eq!(&damaged.pixels[out_i..out_i + 4], &before[out_i..out_i + 4]);
    }

    #[test]
    fn png_deflate_compression_round_trips_and_shrinks_output() {
        let mut fb = FrameBuffer::new(256, 256);
        fb.clear(Color::rgb(24, 30, 42));
        fb.clear_rect(Rect::new(32.0, 48.0, 192.0, 160.0), Color::rgb(56, 189, 248));

        let raw = fb.to_png_bytes_with_compression(0).expect("uncompressed png");
        let cmp = fb.to_png_bytes().expect("compressed png");
        assert!(
            cmp.len() * 5 < raw.len(),
            "expected compressed PNG ({}) to be >5x smaller than uncompressed ({})",
            cmp.len(),
            raw.len()
        );
        let decoded = decode_png_to_rgba(&cmp, 256, 256).expect("decode compressed png");
        assert_eq!(decoded, fb.pixels);
    }
}
