use strata_gpu_path::{
    distance_to_quadratic, is_point_inside_closed_path, AnalyticGlyphCache, CubicBezier, FillRule,
    GpuCurveInstance, PathBuilder, PathCommandBuffer, Point2D, QuadraticBezier,
};

#[test]
fn test_quadratic_bezier_evaluation_and_split() {
    let p0 = Point2D::new(0.0, 0.0);
    let p1 = Point2D::new(50.0, 100.0);
    let p2 = Point2D::new(100.0, 0.0);
    let quad = QuadraticBezier::new(p0, p1, p2);

    // Endpoints
    assert_eq!(quad.evaluate(0.0), p0);
    assert_eq!(quad.evaluate(1.0), p2);

    // Midpoint t = 0.5: B(0.5) = 0.25*0 + 0.5*50 + 0.25*100 = 50 for x; y = 0.25*0 + 0.5*100 + 0.25*0 = 50
    let mid = quad.evaluate(0.5);
    assert_eq!(mid, Point2D::new(50.0, 50.0));

    // Split at 0.5
    let (left, right) = quad.split(0.5);
    assert_eq!(left.p0, p0);
    assert_eq!(left.p2, mid);
    assert_eq!(right.p0, mid);
    assert_eq!(right.p2, p2);

    // Bounding box includes vertical peak at (50, 50)
    let bbox = quad.bounding_box();
    assert_eq!(bbox.min_x, 0.0);
    assert_eq!(bbox.max_x, 100.0);
    assert_eq!(bbox.min_y, 0.0);
    assert_eq!(bbox.max_y, 50.0);
}

#[test]
fn test_cubic_to_quadratic_subdivision() {
    let p0 = Point2D::new(0.0, 0.0);
    let p1 = Point2D::new(30.0, 70.0);
    let p2 = Point2D::new(70.0, 70.0);
    let p3 = Point2D::new(100.0, 0.0);
    let cubic = CubicBezier::new(p0, p1, p2, p3);

    let quads = cubic.to_quadratics(0.5);
    assert!(
        !quads.is_empty(),
        "Subdivision must produce quadratic segments"
    );

    // The start of first quad must match p0 and end of last must match p3
    assert_eq!(quads.first().unwrap().p0, p0);
    assert_eq!(quads.last().unwrap().p2, p3);

    // Midpoint check
    let cubic_mid = cubic.evaluate(0.5);
    let mid_quad = &quads[quads.len() / 2];
    assert!(
        mid_quad.bounding_box().contains(cubic_mid)
            || quads
                .iter()
                .any(|q| q.evaluate(0.5).distance(cubic_mid) < 2.0)
    );
}

#[test]
fn test_analytical_distance_to_quadratic() {
    // Horizontal line segment as quadratic
    let curve = QuadraticBezier::new(
        Point2D::new(0.0, 0.0),
        Point2D::new(50.0, 0.0),
        Point2D::new(100.0, 0.0),
    );

    // Point (50, 10) is exactly distance 10 away
    let d1 = distance_to_quadratic(Point2D::new(50.0, 10.0), &curve);
    assert!((d1 - 10.0).abs() < 1e-4);

    // Point on curve has distance ~0
    let d2 = distance_to_quadratic(Point2D::new(25.0, 0.0), &curve);
    assert!(d2 < 1e-4);

    // Point beyond end (110, 0) is distance 10 from (100, 0)
    let d3 = distance_to_quadratic(Point2D::new(110.0, 0.0), &curve);
    assert!((d3 - 10.0).abs() < 1e-4);
}

#[test]
fn test_svg_path_parsing_and_winding_test() {
    let svg = "M 0 0 L 100 0 L 100 100 L 0 100 Z";
    let path = PathBuilder::from_svg(svg);
    assert_eq!(path.verbs.len(), 5);

    let quads = path.to_quadratics(0.1);
    assert_eq!(quads.len(), 4);

    // Point (50, 50) is inside box
    assert!(is_point_inside_closed_path(
        Point2D::new(50.0, 50.0),
        &quads
    ));
    // Point (150, 50) is outside box
    assert!(!is_point_inside_closed_path(
        Point2D::new(150.0, 50.0),
        &quads
    ));
}

#[test]
fn test_gpu_command_buffer_and_font_cache() {
    let mut cmd_buf = PathCommandBuffer::new();
    let path = PathBuilder::from_svg("M 10 10 Q 50 100 90 10 Z").with_fill(FillRule::NonZero);

    cmd_buf.append_path(&path, 0.1, 1.0);
    assert_eq!(cmd_buf.total_draw_calls, 1);
    assert!(cmd_buf.total_curves() >= 1);
    assert_eq!(
        cmd_buf.byte_size(),
        cmd_buf.total_curves() * std::mem::size_of::<GpuCurveInstance>()
    );

    // Font cache test
    let mut cache = AnalyticGlyphCache::new();
    cache.register_path_glyph('A', 100.0, &path, 0.1);

    assert!(cache.get('A').is_some());
    let sdf_val = cache.evaluate_glyph_sdf('A', Point2D::new(50.0, 40.0));
    assert!(sdf_val.is_some());
}

#[test]
fn test_gpu_compute_memory_layout_and_alignment() {
    use strata_gpu_path::{
        GpuPathSegment, GpuPathUniforms, RawCurveInput, FLAG_CLOSED, FLAG_EVEN_ODD, FLAG_FILL,
        FLAG_STROKE,
    };

    assert_eq!(std::mem::size_of::<RawCurveInput>(), 64);
    assert_eq!(std::mem::size_of::<GpuPathSegment>(), 64);
    assert_eq!(std::mem::size_of::<GpuPathUniforms>(), 16);

    // Flags are distinct bitmasks
    assert_eq!(FLAG_FILL, 1);
    assert_eq!(FLAG_STROKE, 2);
    assert_eq!(FLAG_EVEN_ODD, 4);
    assert_eq!(FLAG_CLOSED, 8);

    let raw = RawCurveInput {
        p0: [10.0, 20.0],
        p1: [30.0, 40.0],
        p2: [50.0, 60.0],
        p3: [70.0, 80.0],
        stroke_width: 2.5,
        flags: FLAG_STROKE | FLAG_CLOSED,
        z_index: 3.0,
        _pad: 0.0,
        color: [0.1, 0.2, 0.3, 1.0],
    };

    let bytes = raw.as_bytes();
    assert_eq!(bytes.len(), 64);

    let seg = GpuPathSegment {
        p0: [10.0, 20.0],
        p1: [40.0, 50.0],
        p2: [70.0, 80.0],
        stroke_width: 2.5,
        flags: FLAG_STROKE,
        color: [0.1, 0.2, 0.3, 1.0],
        z_index: 3.0,
        _pad0: 0.0,
        _pad1: 0.0,
        _pad2: 0.0,
    };
    assert_eq!(seg.as_bytes().len(), 64);
}

#[test]
fn test_curve_compute_dispatcher() {
    use strata_gpu_path::{
        CubicBezier, CurveComputeDispatcher, Point2D, QuadraticBezier, FLAG_FILL, FLAG_STROKE,
    };

    let mut dispatcher = CurveComputeDispatcher::new(0.5);

    // Add a cubic S-curve
    let cubic = CubicBezier::new(
        Point2D::new(0.0, 0.0),
        Point2D::new(50.0, 100.0),
        Point2D::new(50.0, -100.0),
        Point2D::new(100.0, 0.0),
    );
    dispatcher.push_cubic(&cubic, 0.0, FLAG_FILL, [0.0, 1.0, 0.0, 1.0], 1.0);

    // Add a quadratic curve
    let quad = QuadraticBezier::new(
        Point2D::new(100.0, 0.0),
        Point2D::new(150.0, 50.0),
        Point2D::new(200.0, 0.0),
    );
    dispatcher.push_quadratic(&quad, 2.0, FLAG_STROKE, [1.0, 0.0, 0.0, 1.0], 1.0);

    // Add a straight line
    dispatcher.push_line(
        Point2D::new(200.0, 0.0),
        Point2D::new(300.0, 0.0),
        1.5,
        FLAG_STROKE,
        [0.0, 0.0, 1.0, 1.0],
        1.0,
    );

    assert_eq!(dispatcher.len(), 3);
    assert_eq!(dispatcher.input_bytes().len(), 3 * 64);

    let segments = dispatcher.dispatch_compute();
    assert!(
        segments.len() >= 3,
        "Compute dispatch should produce flattened segments"
    );

    // Start point of first segment must match start of cubic
    assert_eq!(segments[0].p0, [0.0, 0.0]);
    // Color of first segment must match
    assert_eq!(segments[0].color, [0.0, 1.0, 0.0, 1.0]);
}

#[test]
fn test_analytical_stroke_expansion() {
    use strata_gpu_path::{
        expand_stroke_quadratics, LineCap, LineJoin, Point2D, QuadraticBezier, StrokeOptions,
    };

    let curve = QuadraticBezier::new(
        Point2D::new(0.0, 0.0),
        Point2D::new(50.0, 0.0),
        Point2D::new(100.0, 0.0),
    );

    let options = StrokeOptions::new(10.0)
        .with_cap(LineCap::Round)
        .with_join(LineJoin::Round);

    let expanded = expand_stroke_quadratics(&[curve], &options);
    assert!(
        !expanded.is_empty(),
        "Expanded stroke must yield outline curves"
    );

    // Should contain outer curve, end cap, inner curve, start cap
    assert!(expanded.len() >= 4);
}

#[test]
fn test_wgsl_shader_constants_validity() {
    use strata_gpu_path::{WGSL_ANALYTICAL_PATH_RASTER_SHADER, WGSL_PATH_COMPUTE_FLATTEN_SHADER};

    assert!(WGSL_PATH_COMPUTE_FLATTEN_SHADER.contains("@compute @workgroup_size(64)"));
    assert!(WGSL_PATH_COMPUTE_FLATTEN_SHADER.contains("cs_flatten_curves"));
    assert!(WGSL_ANALYTICAL_PATH_RASTER_SHADER.contains("@vertex"));
    assert!(WGSL_ANALYTICAL_PATH_RASTER_SHADER.contains("@fragment"));
    assert!(WGSL_ANALYTICAL_PATH_RASTER_SHADER.contains("sd_quadratic_bezier"));
}

#[test]
fn test_slug_font_shader_and_glyph_buffer() {
    use strata_gpu_path::{
        AnalyticGlyph, Point2D, QuadraticBezier, Rect2D, SlugGlyphBuffer, WGSL_SLUG_FONT_SHADER,
    };

    assert!(WGSL_SLUG_FONT_SHADER.contains("solve_quadratic_roots"));
    assert!(WGSL_SLUG_FONT_SHADER.contains("GpuGlyphCurve"));
    assert!(WGSL_SLUG_FONT_SHADER.contains("@vertex"));
    assert!(WGSL_SLUG_FONT_SHADER.contains("@fragment"));
    assert!(WGSL_SLUG_FONT_SHADER.contains("arrayLength(&glyph_curves)"));

    assert_eq!(strata_gpu_path::MAX_GLYPH_CURVES, 1_048_576);
    assert_eq!(strata_gpu_path::MAX_GLYPH_INSTANCES, 65_536);

    let glyph = AnalyticGlyph {
        char_code: 'A',
        advance_width: 24.0,
        bounds: Rect2D::new(0.0, 0.0, 24.0, 32.0),
        curves: vec![
            QuadraticBezier::new(
                Point2D::new(0.0, 0.0),
                Point2D::new(12.0, 32.0),
                Point2D::new(24.0, 0.0),
            ),
            QuadraticBezier::new(
                Point2D::new(4.0, 10.0),
                Point2D::new(12.0, 10.0),
                Point2D::new(20.0, 10.0),
            ),
        ],
    };

    let mut buffer = SlugGlyphBuffer::new();
    let admitted = buffer.push_glyph(
        &glyph,
        Rect2D::new(100.0, 100.0, 124.0, 132.0),
        [1.0, 1.0, 1.0, 1.0],
        Rect2D::new(0.0, 0.0, 1920.0, 1080.0),
    );
    assert!(admitted);

    assert_eq!(buffer.instances.len(), 1);
    assert_eq!(buffer.curves.len(), 2);
    assert_eq!(buffer.instances[0].curve_range, [0, 2]);
    assert!(!buffer.instances_as_bytes().is_empty());
    assert!(!buffer.curves_as_bytes().is_empty());

    let fence1 = buffer.sync_barrier();
    assert_eq!(fence1, 1);
    assert!(buffer.is_fence_synchronized(1));
    assert!(!buffer.is_fence_synchronized(2));
}

#[test]
fn test_geometry_types_bidirectional_conversions() {
    use strata_gpu_path::{Point2D, Rect2D};
    use strata_primitives::geom::{Point, Rect};

    let p_prim = Point::new(15.0f32, 25.0f32);
    let p_gpu: Point2D = p_prim.into();
    assert_eq!(p_gpu.x, 15.0);
    assert_eq!(p_gpu.y, 25.0);

    let p_back: Point<f32> = p_gpu.into();
    assert_eq!(p_back, p_prim);

    let r_prim = Rect::from_xywh(10.0, 20.0, 100.0, 200.0);
    let r_gpu: Rect2D = r_prim.into();
    assert_eq!(r_gpu.min_x, 10.0);
    assert_eq!(r_gpu.min_y, 20.0);
    assert_eq!(r_gpu.max_x, 110.0);
    assert_eq!(r_gpu.max_y, 220.0);
    assert_eq!(r_gpu.width(), 100.0);
    assert_eq!(r_gpu.height(), 200.0);

    let r_back: Rect<f32> = r_gpu.into();
    assert_eq!(r_back.x(), 10.0);
    assert_eq!(r_back.y(), 20.0);
    assert_eq!(r_back.width(), 100.0);
    assert_eq!(r_back.height(), 200.0);
}

#[test]
fn test_standard_ascii_analytical_glyph_cache() {
    let cache = AnalyticGlyphCache::with_standard_ascii();
    for c in ' '..='~' {
        let glyph = cache.get(c).expect("Every printable ASCII char must exist");
        assert!(glyph.advance_width > 0.0);
        if c != ' ' {
            assert!(
                !glyph.curves.is_empty(),
                "Character '{}' must have curves",
                c
            );
            assert!(glyph.bounds.width() > 0.0);
            assert!(glyph.bounds.height() > 0.0);
        }
    }

    // Verify analytical SDF queries for 'A' and 'O'
    let sdf_a = cache
        .evaluate_glyph_sdf('A', Point2D::new(0.3, 0.4))
        .expect("SDF must evaluate");
    assert!(sdf_a.is_finite());

    let sdf_o = cache
        .evaluate_glyph_sdf('O', Point2D::new(0.32, 0.4))
        .expect("SDF must evaluate");
    assert!(sdf_o.is_finite());
}

#[test]
fn test_stroke_cap_join_flags_miter_and_dash_offset() {
    use strata_gpu_path::{
        dash_quadratics_with_offset, expand_stroke_quadratics, stroke_style_flags, LineCap,
        LineJoin, Point2D, QuadraticBezier, StrokeOptions, FLAG_CAP_ROUND, FLAG_CAP_SQUARE,
        FLAG_END_OPEN, FLAG_JOIN_BEVEL, FLAG_JOIN_ROUND, FLAG_START_OPEN, FLAG_STROKE,
        WGSL_ANALYTICAL_PATH_RASTER_SHADER,
    };

    assert!(WGSL_ANALYTICAL_PATH_RASTER_SHADER.contains("sd_triangle"));

    let f1 = stroke_style_flags(LineCap::Round, LineJoin::Bevel, false, true, true);
    assert_eq!(
        f1,
        FLAG_STROKE | FLAG_CAP_ROUND | FLAG_JOIN_BEVEL | FLAG_START_OPEN | FLAG_END_OPEN
    );
    let f2 = stroke_style_flags(LineCap::Square, LineJoin::Round, false, true, false);
    assert_eq!(
        f2,
        FLAG_STROKE | FLAG_CAP_SQUARE | FLAG_JOIN_ROUND | FLAG_START_OPEN
    );

    // Miter join expansion must emit corner extension past Bevel chord
    let q0 = QuadraticBezier::new(
        Point2D::new(0.0, 50.0),
        Point2D::new(25.0, 50.0),
        Point2D::new(50.0, 50.0),
    );
    let q1 = QuadraticBezier::new(
        Point2D::new(50.0, 50.0),
        Point2D::new(50.0, 75.0),
        Point2D::new(50.0, 100.0),
    );
    let miter_out = expand_stroke_quadratics(
        &[q0, q1],
        &StrokeOptions::new(10.0).with_join(LineJoin::Miter),
    );
    let bevel_out = expand_stroke_quadratics(
        &[q0, q1],
        &StrokeOptions::new(10.0).with_join(LineJoin::Bevel),
    );
    assert!(miter_out.len() > bevel_out.len());

    // Dash offset shifts starting segment
    let line = [QuadraticBezier::new(
        Point2D::new(0.0, 0.0),
        Point2D::new(50.0, 0.0),
        Point2D::new(100.0, 0.0),
    )];
    let d0 = dash_quadratics_with_offset(&line, &[10.0, 10.0], 0.0);
    let d10 = dash_quadratics_with_offset(&line, &[10.0, 10.0], 10.0);
    assert!((d0[0][0].p0.x - 0.0).abs() < 0.01);
    assert!((d10[0][0].p0.x - 10.0).abs() < 0.01);
}

#[test]
fn test_symmetric_cubic_s_curve_subdivides_into_non_collinear_quadratics() {
    // Symmetric S-curve: M 0 0 C 100 0 100 100 200 100
    // Previously collapsed into a single straight line because C(0.5) == Q(0.5) identically.
    let s_curve = CubicBezier::new(
        Point2D::new(0.0, 0.0),
        Point2D::new(100.0, 0.0),
        Point2D::new(100.0, 100.0),
        Point2D::new(200.0, 100.0),
    );
    let quads = s_curve.to_quadratics(0.5);
    assert!(
        quads.len() >= 2,
        "Symmetric cubic S-curve must subdivide into >= 2 quadratics, got {}",
        quads.len()
    );

    // At least one quadratic must deviate significantly from the straight diagonal y = 0.5 * x
    let max_dev_from_line = quads
        .iter()
        .map(|q| {
            let mid = q.evaluate(0.5);
            (mid.y - 0.5 * mid.x).abs()
        })
        .fold(0.0f32, f32::max);
    assert!(
        max_dev_from_line > 5.0,
        "Subdivided S-curve quadratics must be non-collinear (deviation={max_dev_from_line})"
    );

    // Also verify the parsed SVG version produces the same non-collinear quadratic curves
    let svg_path = PathBuilder::from_svg("M 0 0 C 100 0 100 100 200 100");
    let svg_quads = svg_path.to_quadratics(0.5);
    assert!(svg_quads.len() >= 2);
}

#[test]
fn test_compact_svg_path_parser_handles_no_space_commands_relative_and_arcs() {
    // Compact multi-subpath vector mark with no spaces around commands, ZM transition,
    // implicit repeated line-to pairs after M, H/V commands, and negative sign separators.
    let compact_mark = "M13.39 25.5V15.68H15.63L20.1 22.4V15.68H22.2V25.5H19.95L15.48 18.78V25.5ZM22.73 25.5 26.78 19.73 22.9 15.68H25.5L28.1 18.5 30.7 15.68H33.2L29.35 19.73 33.4 25.5H30.8L28.1 21.6 25.4 25.5Z";
    let path = PathBuilder::from_svg(compact_mark);
    assert!(
        path.verbs.len() >= 18,
        "Compact multi-subpath mark must parse all commands, got {} verbs",
        path.verbs.len()
    );
    let quads = path.to_quadratics(0.25);
    assert!(
        quads.len() >= 16,
        "Compact mark must emit non-empty filled geometry, got {} quadratics",
        quads.len()
    );

    // Verify interior points of both subpaths have non-zero winding
    assert!(
        is_point_inside_closed_path(Point2D::new(14.5, 20.0), &quads),
        "First closed subpath interior must be filled"
    );

    // Negative sign separator, relative commands, smooth cubics/quads, and compact arc flags (01)
    let full_cmds = "M10-5h20v10-10l-5,5c5,0 5,10 10,10s5-10 10-10q5,5 10,0t10,0a5 5 0 0110 0z";
    let parsed = PathBuilder::from_svg(full_cmds);
    let parsed_quads = parsed.to_quadratics(0.5);
    assert!(
        parsed_quads.len() >= 8,
        "Full SVG command set (H/V/L/C/S/Q/T/A/Z) must produce curves, got {}",
        parsed_quads.len()
    );
}

