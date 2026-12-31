//! Pure-Rust Vector PDF 1.7 Exporter directly from `strata_render::compositor::DisplayList`.
//!
//! Compiles rectangles, cubic-Bezier rounded rects, borders, gradients, vector SVG paths,
//! text runs, embedded RGB/RGBA images, transforms, opacity states, and clip regions directly
//! into spec-compliant PDF 1.7 bytes with exact `xref` byte offsets and optional `FlateDecode`
//! compression (using `miniz_oxide`, zero extra crates).

use crate::compositor::{DisplayList, DrawCommand};
use std::fmt::Write as _;
use strata_layout::Rect;
use strata_style::types::{BorderRadius, Color, FontWeight};

/// Standard print page geometry in PDF points (`72 pt = 1 inch`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PdfPageSize {
    /// ISO 216 A4 (`595.28 x 841.89 pt` = `210 x 297 mm`).
    A4,
    /// US Letter (`612.0 x 792.0 pt` = `8.5 x 11 in`).
    Letter,
    /// Explicit page dimensions in PDF points (`72 pt/in`).
    Custom { width_pt: f32, height_pt: f32 },
}

impl PdfPageSize {
    pub const fn dimensions_pt(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
            Self::Custom {
                width_pt,
                height_pt,
            } => (width_pt, height_pt),
        }
    }
}

/// Configuration controlling pure-Rust Vector PDF 1.7 compilation.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfExportOptions {
    pub page_size: PdfPageSize,
    /// Uniform page margin in PDF points (default: `24.0 pt`).
    pub margin_pt: f32,
    /// Logical CSS DPI reference (`96.0` CSS px per inch -> `0.75 pt/px`).
    pub dpi: f32,
    /// Automatically scale the viewport uniformly to fit inside the printable page box.
    pub fit_to_page: bool,
    /// Compress PDF content & image streams with zlib (`FlateDecode`).
    pub compress_streams: bool,
    pub title: String,
    pub author: String,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            page_size: PdfPageSize::A4,
            margin_pt: 24.0,
            dpi: 96.0,
            fit_to_page: true,
            compress_streams: false,
            title: "Strata Vector Export".into(),
            author: "Strata Engine".into(),
        }
    }
}

struct PdfImageObject {
    name: String,
    width: u32,
    height: u32,
    rgb_bytes: Vec<u8>,
}

/// Compiles a [`DisplayList`] directly into a valid, spec-compliant Vector PDF 1.7 document.
pub fn export_display_list_to_pdf(
    display_list: &DisplayList,
    viewport_width_px: f32,
    viewport_height_px: f32,
    options: &PdfExportOptions,
) -> Vec<u8> {
    let (page_w, page_h) = options.page_size.dimensions_pt();
    let margin = options.margin_pt.max(0.0);
    let avail_w = (page_w - margin * 2.0).max(1.0);
    let avail_h = (page_h - margin * 2.0).max(1.0);
    let vw = viewport_width_px.max(1.0);
    let vh = viewport_height_px.max(1.0);

    let pt_per_px = 72.0 / options.dpi.max(1.0);
    let scale = if options.fit_to_page {
        (avail_w / vw).min(avail_h / vh)
    } else {
        pt_per_px
    };

    let mut content = String::with_capacity(4096);
    let mut images: Vec<PdfImageObject> = Vec::new();
    let mut ext_gstates: Vec<(String, f32)> = Vec::new();

    // Establish CSS top-left origin -> PDF bottom-left origin transform:
    // x_pdf = margin + x_px * scale
    // y_pdf = (page_h - margin) - y_px * scale
    let _ = writeln!(content, "q");
    let _ = writeln!(
        content,
        "{scale:.4} 0 0 {scale:.4} {margin:.3} {:.3} cm",
        page_h - margin
    );

    let flip_y = |y: f32| -y;
    let alpha_f = |a: u8| a as f32 / 255.0;

    for cmd in &display_list.commands {
        match cmd {
            DrawCommand::DrawRect { bounds, color } => {
                if color.a == 0 || bounds.width <= 0.0 || bounds.height <= 0.0 {
                    continue;
                }
                emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(color.a));
                emit_fill_rgb(&mut content, *color);
                let _ = writeln!(
                    content,
                    "{:.3} {:.3} {:.3} {:.3} re f",
                    bounds.x,
                    flip_y(bounds.y + bounds.height),
                    bounds.width,
                    bounds.height
                );
            }
            DrawCommand::DrawRoundedRect {
                bounds,
                color,
                border_radius,
                border_width,
                border_color,
            } => {
                if bounds.width <= 0.0 || bounds.height <= 0.0 {
                    continue;
                }
                if color.a > 0 {
                    emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(color.a));
                    emit_fill_rgb(&mut content, *color);
                    emit_rounded_rect_path(&mut content, *bounds, *border_radius);
                    let _ = writeln!(content, "f");
                }
                if let Some(bc) = border_color {
                    let bw = border_width
                        .top
                        .max(border_width.right)
                        .max(border_width.bottom)
                        .max(border_width.left);
                    if bw > 0.0 && bc.a > 0 {
                        emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(bc.a));
                        emit_stroke_rgb(&mut content, *bc);
                        let _ = writeln!(content, "{bw:.3} w");
                        emit_rounded_rect_path(&mut content, *bounds, *border_radius);
                        let _ = writeln!(content, "S");
                    }
                }
            }
            DrawCommand::DrawLinearGradient {
                bounds,
                stops,
                border_radius,
                ..
            } => {
                if let Some(first) = stops.first() {
                    emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(first.color.a));
                    emit_fill_rgb(&mut content, first.color);
                    emit_rounded_rect_path(&mut content, *bounds, *border_radius);
                    let _ = writeln!(content, "f");
                }
            }
            DrawCommand::DrawBorder {
                bounds,
                widths,
                color,
                border_radius,
                ..
            } => {
                let bw = widths
                    .top
                    .max(widths.right)
                    .max(widths.bottom)
                    .max(widths.left);
                if bw > 0.0 && color.a > 0 {
                    emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(color.a));
                    emit_stroke_rgb(&mut content, *color);
                    let _ = writeln!(content, "{bw:.3} w");
                    emit_rounded_rect_path(&mut content, *bounds, *border_radius);
                    let _ = writeln!(content, "S");
                }
            }
            DrawCommand::DrawText {
                origin,
                text,
                font_size,
                font_weight,
                color,
                is_monospace,
                ..
            } => {
                if text.is_empty() || color.a == 0 {
                    continue;
                }
                emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(color.a));
                emit_fill_rgb(&mut content, *color);
                let font_key = match (*is_monospace, *font_weight) {
                    (true, _) => "/F3",
                    (
                        false,
                        FontWeight::Bold
                        | FontWeight::SemiBold
                        | FontWeight::ExtraBold
                        | FontWeight::Black,
                    ) => "/F2",
                    _ => "/F1",
                };
                let baseline_y = flip_y(origin.1 + font_size * 0.82);
                let _ = writeln!(
                    content,
                    "BT {font_key} {:.2} Tf 1 0 0 1 {:.3} {:.3} Tm ({}) Tj ET",
                    font_size.max(1.0),
                    origin.0,
                    baseline_y,
                    escape_pdf_string(text)
                );
            }
            DrawCommand::DrawTextFragments { fragments } => {
                for frag in fragments {
                    if frag.text.is_empty() || frag.style.color.a == 0 {
                        continue;
                    }
                    emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(frag.style.color.a));
                    emit_fill_rgb(&mut content, frag.style.color);
                    let font_key = if frag.style.is_monospace {
                        "/F3"
                    } else {
                        "/F1"
                    };
                    let baseline_y = flip_y(frag.bounds.y + frag.style.font_size * 0.82);
                    let _ = writeln!(
                        content,
                        "BT {font_key} {:.2} Tf 1 0 0 1 {:.3} {:.3} Tm ({}) Tj ET",
                        frag.style.font_size.max(1.0),
                        frag.bounds.x,
                        baseline_y,
                        escape_pdf_string(&frag.text)
                    );
                }
            }
            DrawCommand::DrawSvgPath {
                bounds,
                path_data,
                stroke_color,
                fill_color,
                fill_gradient,
                stroke_gradient,
                stroke_width,
                view_box,
                ..
            } => {
                let sx = if view_box.0 > 0.0 {
                    bounds.width / view_box.0
                } else {
                    1.0
                };
                let sy = if view_box.1 > 0.0 {
                    bounds.height / view_box.1
                } else {
                    1.0
                };
                let path_ops = svg_path_to_pdf_ops(path_data, bounds.x, bounds.y, sx, sy);
                if path_ops.is_empty() {
                    continue;
                }
                let effective_fill =
                    (*fill_color).or_else(|| fill_gradient.as_ref().and_then(|g| g.fallback_color()));
                let effective_stroke = (*stroke_color)
                    .or_else(|| stroke_gradient.as_ref().and_then(|g| g.fallback_color()));
                if let Some(fc) = effective_fill {
                    if fc.a > 0 {
                        emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(fc.a));
                        emit_fill_rgb(&mut content, fc);
                        content.push_str(&path_ops);
                        let _ = writeln!(content, "f");
                    }
                }
                if let Some(sc) = effective_stroke {
                    if sc.a > 0 && *stroke_width > 0.0 {
                        emit_alpha_state(&mut content, &mut ext_gstates, alpha_f(sc.a));
                        emit_stroke_rgb(&mut content, sc);
                        let _ = writeln!(content, "{:.3} w", stroke_width);
                        content.push_str(&path_ops);
                        let _ = writeln!(content, "S");
                    }
                }
            }
            DrawCommand::DrawImage {
                bounds,
                image,
                object_fit,
            } => {
                if image.width > 0 && image.height > 0 && !image.data.is_empty() {
                    let img_idx = images.len() + 1;
                    let name = format!("Im{img_idx}");
                    let mut rgb = Vec::with_capacity((image.width * image.height * 3) as usize);
                    for px in image.data.chunks_exact(4) {
                        rgb.push(px[0]);
                        rgb.push(px[1]);
                        rgb.push(px[2]);
                    }
                    images.push(PdfImageObject {
                        name: name.clone(),
                        width: image.width,
                        height: image.height,
                        rgb_bytes: rgb,
                    });
                    let dest = crate::compositor::compute_object_fit_rect(
                        *bounds,
                        image.width,
                        image.height,
                        *object_fit,
                    );
                    let _ = writeln!(
                        content,
                        "q {:.3} {:.3} {:.3} {:.3} re W n {:.3} 0 0 {:.3} {:.3} {:.3} cm /{name} Do Q",
                        bounds.x,
                        flip_y(bounds.y + bounds.height),
                        bounds.width,
                        bounds.height,
                        dest.width,
                        dest.height,
                        dest.x,
                        flip_y(dest.y + dest.height)
                    );
                }
            }
            DrawCommand::PushClip { bounds, radius } => {
                let _ = writeln!(content, "q");
                emit_rounded_rect_path(&mut content, *bounds, *radius);
                let _ = writeln!(content, "W n");
            }
            DrawCommand::PopClip => {
                let _ = writeln!(content, "Q");
            }
            DrawCommand::PushOpacity { alpha } => {
                let _ = writeln!(content, "q");
                emit_alpha_state(&mut content, &mut ext_gstates, *alpha);
            }
            DrawCommand::PopOpacity => {
                let _ = writeln!(content, "Q");
            }
            DrawCommand::PushTransform { matrix } => {
                let m = &matrix.m;
                // Extract 2D affine components `[a b c d e f]` from column-major 4x4 matrix
                let _ = writeln!(
                    content,
                    "q {:.4} {:.4} {:.4} {:.4} {:.3} {:.3} cm",
                    m[0], -m[1], -m[4], m[5], m[12], -m[13]
                );
            }
            DrawCommand::DrawCanvas2D { bounds, commands } => {
                if bounds.width > 0.0 && bounds.height > 0.0 && !commands.is_empty() {
                    emit_canvas2d_pdf_commands(&mut content, &mut ext_gstates, *bounds, commands);
                }
            }
            DrawCommand::PopTransform => {
                let _ = writeln!(content, "Q");
            }
            _ => {}
        }
    }

    let _ = writeln!(content, "Q");

    assemble_pdf_document(
        page_w,
        page_h,
        content.as_bytes(),
        &images,
        &ext_gstates,
        options,
    )
}

fn emit_fill_rgb(out: &mut String, color: Color) {
    let _ = writeln!(
        out,
        "{:.4} {:.4} {:.4} rg",
        color.r as f32 / 255.0,
        color.g as f32 / 255.0,
        color.b as f32 / 255.0
    );
}

fn emit_stroke_rgb(out: &mut String, color: Color) {
    let _ = writeln!(
        out,
        "{:.4} {:.4} {:.4} RG",
        color.r as f32 / 255.0,
        color.g as f32 / 255.0,
        color.b as f32 / 255.0
    );
}

fn emit_alpha_state(out: &mut String, gstates: &mut Vec<(String, f32)>, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if (a - 1.0).abs() < 0.005 {
        return;
    }
    let key = if let Some((existing, _)) = gstates.iter().find(|(_, v)| (*v - a).abs() < 0.005) {
        existing.clone()
    } else {
        let name = format!("GS{}", gstates.len() + 1);
        gstates.push((name.clone(), a));
        name
    };
    let _ = writeln!(out, "/{key} gs");
}

/// Emits a closed rounded rectangle path using exact cubic Bezier corner arcs ($\kappa = 0.55228475$).
fn emit_rounded_rect_path(out: &mut String, b: Rect, r: BorderRadius) {
    let max_r = (b.width * 0.5).min(b.height * 0.5).max(0.0);
    let tl = r.top_left.clamp(0.0, max_r);
    let tr = r.top_right.clamp(0.0, max_r);
    let br = r.bottom_right.clamp(0.0, max_r);
    let bl = r.bottom_left.clamp(0.0, max_r);

    let x0 = b.x;
    let x1 = b.x + b.width;
    let y_top = -b.y;
    let y_bot = -(b.y + b.height);

    if tl < 0.01 && tr < 0.01 && br < 0.01 && bl < 0.01 {
        let _ = writeln!(out, "{x0:.3} {y_bot:.3} {:.3} {:.3} re", b.width, b.height);
        return;
    }

    const K: f32 = 0.552_284_8;
    let _ = writeln!(out, "{:.3} {:.3} m", x0 + tl, y_top);
    let _ = writeln!(out, "{:.3} {:.3} l", x1 - tr, y_top);
    if tr > 0.01 {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            x1 - tr * (1.0 - K),
            y_top,
            x1,
            y_top - tr * (1.0 - K),
            x1,
            y_top - tr
        );
    }
    let _ = writeln!(out, "{:.3} {:.3} l", x1, y_bot + br);
    if br > 0.01 {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            x1,
            y_bot + br * (1.0 - K),
            x1 - br * (1.0 - K),
            y_bot,
            x1 - br,
            y_bot
        );
    }
    let _ = writeln!(out, "{:.3} {:.3} l", x0 + bl, y_bot);
    if bl > 0.01 {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            x0 + bl * (1.0 - K),
            y_bot,
            x0,
            y_bot + bl * (1.0 - K),
            x0,
            y_bot + bl
        );
    }
    let _ = writeln!(out, "{:.3} {:.3} l", x0, y_top - tl);
    if tl > 0.01 {
        let _ = writeln!(
            out,
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
            x0,
            y_top - tl * (1.0 - K),
            x0 + tl * (1.0 - K),
            y_top,
            x0 + tl,
            y_top
        );
    }
    let _ = writeln!(out, "h");
}

/// Minimal SVG `d` path translator (`M`/`m`, `L`/`l`, `H`/`h`, `V`/`v`, `C`/`c`, `Z`/`z`) to PDF operators.
fn svg_path_to_pdf_ops(d: &str, ox: f32, oy: f32, sx: f32, sy: f32) -> String {
    let mut out = String::new();
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push(ch.to_string());
        } else if ch.is_ascii_whitespace() || ch == ',' {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let mut i = 0;
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let mut cmd = ' ';
    let tx = |x: f32| ox + x * sx;
    let ty = |y: f32| -(oy + y * sy);

    while i < tokens.len() {
        if tokens[i].len() == 1 && tokens[i].chars().next().unwrap().is_ascii_alphabetic() {
            cmd = tokens[i].chars().next().unwrap();
            i += 1;
        }
        match cmd {
            'M' | 'L' if i + 1 < tokens.len() => {
                if let (Ok(x), Ok(y)) = (tokens[i].parse::<f32>(), tokens[i + 1].parse::<f32>()) {
                    cx = x;
                    cy = y;
                    let op = if cmd == 'M' { 'm' } else { 'l' };
                    let _ = writeln!(out, "{:.3} {:.3} {op}", tx(cx), ty(cy));
                    if cmd == 'M' {
                        cmd = 'L';
                    }
                }
                i += 2;
            }
            'm' | 'l' if i + 1 < tokens.len() => {
                if let (Ok(dx), Ok(dy)) = (tokens[i].parse::<f32>(), tokens[i + 1].parse::<f32>()) {
                    cx += dx;
                    cy += dy;
                    let op = if cmd == 'm' { 'm' } else { 'l' };
                    let _ = writeln!(out, "{:.3} {:.3} {op}", tx(cx), ty(cy));
                    if cmd == 'm' {
                        cmd = 'l';
                    }
                }
                i += 2;
            }
            'H' if i < tokens.len() => {
                if let Ok(x) = tokens[i].parse::<f32>() {
                    cx = x;
                    let _ = writeln!(out, "{:.3} {:.3} l", tx(cx), ty(cy));
                }
                i += 1;
            }
            'V' if i < tokens.len() => {
                if let Ok(y) = tokens[i].parse::<f32>() {
                    cy = y;
                    let _ = writeln!(out, "{:.3} {:.3} l", tx(cx), ty(cy));
                }
                i += 1;
            }
            'C' if i + 5 < tokens.len() => {
                if let (Ok(x1), Ok(y1), Ok(x2), Ok(y2), Ok(x), Ok(y)) = (
                    tokens[i].parse::<f32>(),
                    tokens[i + 1].parse::<f32>(),
                    tokens[i + 2].parse::<f32>(),
                    tokens[i + 3].parse::<f32>(),
                    tokens[i + 4].parse::<f32>(),
                    tokens[i + 5].parse::<f32>(),
                ) {
                    cx = x;
                    cy = y;
                    let _ = writeln!(
                        out,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        tx(x1),
                        ty(y1),
                        tx(x2),
                        ty(y2),
                        tx(x),
                        ty(y)
                    );
                }
                i += 6;
            }
            'Z' | 'z' => {
                let _ = writeln!(out, "h");
                cmd = ' ';
            }
            _ => i += 1,
        }
    }
    out
}

fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\n' | '\r' => out.push(' '),
            c if c.is_ascii() => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

fn assemble_pdf_document(
    page_w: f32,
    page_h: f32,
    raw_content: &[u8],
    images: &[PdfImageObject],
    ext_gstates: &[(String, f32)],
    options: &PdfExportOptions,
) -> Vec<u8> {
    let mut pdf = Vec::with_capacity(raw_content.len() + 2048);
    // Binary comment marker per PDF 1.7 Section 7.5.2
    pdf.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets: Vec<usize> = Vec::new();
    let push_obj = |pdf: &mut Vec<u8>, offsets: &mut Vec<usize>, id: usize, body: &[u8]| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    };

    // Object ID layout:
    // 1: Catalog
    // 2: Pages
    // 3: Page
    // 4: Font F1 (Helvetica)
    // 5: Font F2 (Helvetica-Bold)
    // 6: Font F3 (Courier)
    // 7: Info dictionary
    // 8: Content stream
    // 9..: Image XObjects (one per image)
    let first_img_id = 9usize;

    push_obj(
        &mut pdf,
        &mut offsets,
        1,
        b"<< /Type /Catalog /Pages 2 0 R >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        2,
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    );

    // Build Page Resources dictionary (Fonts + ExtGStates + Image XObjects)
    let mut resources = String::from("<< /Font << /F1 4 0 R /F2 5 0 R /F3 6 0 R >>");
    if !ext_gstates.is_empty() {
        resources.push_str(" /ExtGState <<");
        for (name, alpha) in ext_gstates {
            let _ = write!(
                resources,
                " /{name} << /Type /ExtGState /ca {alpha:.3} /CA {alpha:.3} >>"
            );
        }
        resources.push_str(" >>");
    }
    if !images.is_empty() {
        resources.push_str(" /XObject <<");
        for (idx, img) in images.iter().enumerate() {
            let _ = write!(resources, " /{} {} 0 R", img.name, first_img_id + idx);
        }
        resources.push_str(" >>");
    }
    resources.push_str(" >>");

    let page_dict = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}] /Resources {resources} /Contents 8 0 R >>"
    );
    push_obj(&mut pdf, &mut offsets, 3, page_dict.as_bytes());

    push_obj(
        &mut pdf,
        &mut offsets,
        4,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        5,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>",
    );
    push_obj(
        &mut pdf,
        &mut offsets,
        6,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
    );

    let info_dict = format!(
        "<< /Title ({}) /Author ({}) /Producer (Strata Pure-Rust Vector PDF 1.7 Engine) >>",
        escape_pdf_string(&options.title),
        escape_pdf_string(&options.author)
    );
    push_obj(&mut pdf, &mut offsets, 7, info_dict.as_bytes());

    // Object 8: Content stream (optionally FlateDecode compressed via miniz_oxide)
    let (stream_bytes, filter_clause) = if options.compress_streams {
        (
            miniz_oxide::deflate::compress_to_vec_zlib(raw_content, 6),
            " /Filter /FlateDecode",
        )
    } else {
        (raw_content.to_vec(), "")
    };
    let mut content_obj = Vec::with_capacity(stream_bytes.len() + 96);
    content_obj.extend_from_slice(
        format!(
            "<< /Length {}{filter_clause} >>\nstream\n",
            stream_bytes.len()
        )
        .as_bytes(),
    );
    content_obj.extend_from_slice(&stream_bytes);
    content_obj.extend_from_slice(b"\nendstream");
    push_obj(&mut pdf, &mut offsets, 8, &content_obj);

    // Objects 9+: Embedded RGB Image XObjects
    for (idx, img) in images.iter().enumerate() {
        let (img_data, img_filter) = if options.compress_streams {
            (
                miniz_oxide::deflate::compress_to_vec_zlib(&img.rgb_bytes, 6),
                " /Filter /FlateDecode",
            )
        } else {
            (img.rgb_bytes.clone(), "")
        };
        let mut obj = Vec::with_capacity(img_data.len() + 160);
        obj.extend_from_slice(
            format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length {}{img_filter} >>\nstream\n",
                img.width,
                img.height,
                img_data.len()
            )
            .as_bytes(),
        );
        obj.extend_from_slice(&img_data);
        obj.extend_from_slice(b"\nendstream");
        push_obj(&mut pdf, &mut offsets, first_img_id + idx, &obj);
    }

    // Exact spec-compliant xref table
    let xref_offset = pdf.len();
    let total_objs = offsets.len() + 1;
    pdf.extend_from_slice(format!("xref\n0 {total_objs}\n").as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {total_objs} /Root 1 0 R /Info 7 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
        )
        .as_bytes(),
    );

    pdf
}

/// Emits native vector PDF 1.7 operators for [`DrawCommand::DrawCanvas2D`], clipped to `bounds`.
fn emit_canvas2d_pdf_commands(
    out: &mut String,
    ext_gstates: &mut Vec<(String, f32)>,
    bounds: Rect,
    commands: &[crate::canvas2d::CanvasCommand],
) {
    use crate::canvas2d::{
        CanvasCommand, CanvasLineCap, CanvasLineJoin, CanvasTextAlign, CanvasTextBaseline,
    };

    let flip_y = |y: f32| -y;
    let alpha_f = |a: u8| a as f32 / 255.0;
    let ox = bounds.x;
    let oy = bounds.y;

    let _ = writeln!(out, "q");
    let _ = writeln!(
        out,
        "{:.3} {:.3} {:.3} {:.3} re W n",
        bounds.x,
        flip_y(bounds.y + bounds.height),
        bounds.width,
        bounds.height
    );

    let mut save_depth: usize = 0;

    for cmd in commands {
        match cmd {
            CanvasCommand::Save => {
                save_depth += 1;
                let _ = writeln!(out, "q");
            }
            CanvasCommand::Restore => {
                if save_depth > 0 {
                    save_depth -= 1;
                    let _ = writeln!(out, "Q");
                }
            }
            CanvasCommand::SetLineCap(cap) => {
                let code = match cap {
                    CanvasLineCap::Butt => 0,
                    CanvasLineCap::Round => 1,
                    CanvasLineCap::Square => 2,
                };
                let _ = writeln!(out, "{code} J");
            }
            CanvasCommand::SetLineJoin(join) => {
                let code = match join {
                    CanvasLineJoin::Miter => 0,
                    CanvasLineJoin::Round => 1,
                    CanvasLineJoin::Bevel => 2,
                };
                let _ = writeln!(out, "{code} j");
            }
            CanvasCommand::SetLineDash { segments, offset } => {
                if segments.is_empty() {
                    let _ = writeln!(out, "[] 0 d");
                } else {
                    let parts: Vec<String> = segments
                        .iter()
                        .map(|s| format!("{:.3}", s.max(0.0)))
                        .collect();
                    let _ = writeln!(out, "[{}] {:.3} d", parts.join(" "), offset);
                }
            }
            CanvasCommand::ClipPath { verbs } => {
                if emit_canvas_verbs_pdf(out, verbs, ox, oy) {
                    let _ = writeln!(out, "W n");
                }
            }
            CanvasCommand::ClearRect { .. } => {}
            CanvasCommand::FillGradientRect {
                bounds: r, stops, ..
            } => {
                if stops.is_empty() || r.width <= 0.0 || r.height <= 0.0 {
                    continue;
                }
                let bands = 16usize;
                let bw = r.width / bands as f32;
                let sample = |t: f32| -> Color {
                    if t <= stops[0].0 {
                        return stops[0].1;
                    }
                    for pair in stops.windows(2) {
                        if t <= pair[1].0 {
                            let span = (pair[1].0 - pair[0].0).max(1e-6);
                            let u = ((t - pair[0].0) / span).clamp(0.0, 1.0);
                            return Color::from_f32(
                                pair[0].1.r() + (pair[1].1.r() - pair[0].1.r()) * u,
                                pair[0].1.g() + (pair[1].1.g() - pair[0].1.g()) * u,
                                pair[0].1.b() + (pair[1].1.b() - pair[0].1.b()) * u,
                                pair[0].1.a() + (pair[1].1.a() - pair[0].1.a()) * u,
                            );
                        }
                    }
                    stops.last().unwrap().1
                };
                for i in 0..bands {
                    let t = (i as f32 + 0.5) / bands as f32;
                    let col = sample(t);
                    if col.a == 0 {
                        continue;
                    }
                    emit_alpha_state(out, ext_gstates, alpha_f(col.a));
                    emit_fill_rgb(out, col);
                    let _ = writeln!(
                        out,
                        "{:.3} {:.3} {:.3} {:.3} re f",
                        ox + r.x + i as f32 * bw,
                        flip_y(oy + r.y + r.height),
                        bw + 0.1,
                        r.height
                    );
                }
            }
            CanvasCommand::FillRect { bounds: r, color } => {
                if color.a == 0 || r.width <= 0.0 || r.height <= 0.0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_fill_rgb(out, *color);
                let _ = writeln!(
                    out,
                    "{:.3} {:.3} {:.3} {:.3} re f",
                    ox + r.x,
                    flip_y(oy + r.y + r.height),
                    r.width,
                    r.height
                );
            }
            CanvasCommand::StrokeRect {
                bounds: r,
                color,
                line_width,
            } => {
                if color.a == 0 || *line_width <= 0.0 || r.width <= 0.0 || r.height <= 0.0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_stroke_rgb(out, *color);
                let _ = writeln!(out, "{:.3} w", line_width);
                let _ = writeln!(
                    out,
                    "{:.3} {:.3} {:.3} {:.3} re S",
                    ox + r.x,
                    flip_y(oy + r.y + r.height),
                    r.width,
                    r.height
                );
            }
            CanvasCommand::DrawLine {
                p0,
                p1,
                color,
                line_width,
            } => {
                if color.a == 0 || *line_width <= 0.0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_stroke_rgb(out, *color);
                let _ = writeln!(out, "{:.3} w", line_width);
                let _ = writeln!(
                    out,
                    "{:.3} {:.3} m {:.3} {:.3} l S",
                    ox + p0.0,
                    flip_y(oy + p0.1),
                    ox + p1.0,
                    flip_y(oy + p1.1)
                );
            }
            CanvasCommand::DrawCircle {
                center,
                radius,
                fill_color,
                stroke_color,
                line_width,
            } => {
                if *radius <= 0.0 {
                    continue;
                }
                let do_fill = fill_color.filter(|c| c.a > 0);
                let do_stroke = stroke_color.filter(|c| c.a > 0 && *line_width > 0.0);
                if do_fill.is_none() && do_stroke.is_none() {
                    continue;
                }
                let cx = ox + center.0;
                let cy = flip_y(oy + center.1);
                let r = *radius;
                let k = r * 0.552_284_8;
                let emit_circle = |dst: &mut String| {
                    let _ = writeln!(dst, "{:.3} {:.3} m", cx + r, cy);
                    let _ = writeln!(
                        dst,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        cx + r,
                        cy + k,
                        cx + k,
                        cy + r,
                        cx,
                        cy + r
                    );
                    let _ = writeln!(
                        dst,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        cx - k,
                        cy + r,
                        cx - r,
                        cy + k,
                        cx - r,
                        cy
                    );
                    let _ = writeln!(
                        dst,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        cx - r,
                        cy - k,
                        cx - k,
                        cy - r,
                        cx,
                        cy - r
                    );
                    let _ = writeln!(
                        dst,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c h",
                        cx + k,
                        cy - r,
                        cx + r,
                        cy - k,
                        cx + r,
                        cy
                    );
                };
                if let Some(fc) = do_fill {
                    emit_alpha_state(out, ext_gstates, alpha_f(fc.a));
                    emit_fill_rgb(out, fc);
                    emit_circle(out);
                    let _ = writeln!(out, "f");
                }
                if let Some(sc) = do_stroke {
                    emit_alpha_state(out, ext_gstates, alpha_f(sc.a));
                    emit_stroke_rgb(out, sc);
                    let _ = writeln!(out, "{:.3} w", line_width);
                    emit_circle(out);
                    let _ = writeln!(out, "S");
                }
            }
            CanvasCommand::DrawPath {
                verbs,
                fill_color,
                stroke_color,
                line_width,
            } => {
                if verbs.is_empty() {
                    continue;
                }
                if let Some(fc) = fill_color {
                    if fc.a > 0 {
                        emit_alpha_state(out, ext_gstates, alpha_f(fc.a));
                        emit_fill_rgb(out, *fc);
                        if emit_canvas_verbs_pdf(out, verbs, ox, oy) {
                            let _ = writeln!(out, "f");
                        }
                    }
                }
                if let Some(sc) = stroke_color {
                    if sc.a > 0 && *line_width > 0.0 {
                        emit_alpha_state(out, ext_gstates, alpha_f(sc.a));
                        emit_stroke_rgb(out, *sc);
                        let _ = writeln!(out, "{:.3} w", line_width);
                        if emit_canvas_verbs_pdf(out, verbs, ox, oy) {
                            let _ = writeln!(out, "S");
                        }
                    }
                }
            }
            CanvasCommand::FillText {
                text,
                x,
                y,
                color,
                font_size,
                font_family,
                font_weight,
                text_align,
                text_baseline,
                ..
            } => {
                if text.is_empty() || color.a == 0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_fill_rgb(out, *color);
                let is_mono = font_family.to_ascii_lowercase().contains("mono")
                    || font_family.to_ascii_lowercase().contains("courier");
                let font_key = if is_mono {
                    "/F3"
                } else if *font_weight >= 600 {
                    "/F2"
                } else {
                    "/F1"
                };
                let metrics = crate::canvas2d::measure_canvas_text_metrics(
                    text,
                    *font_size,
                    font_family,
                    *font_weight,
                    false,
                );
                let aligned_x = match text_align {
                    CanvasTextAlign::Center => *x - metrics.width * 0.5,
                    CanvasTextAlign::Right | CanvasTextAlign::End => *x - metrics.width,
                    CanvasTextAlign::Left | CanvasTextAlign::Start => *x,
                };
                let baseline_y_css = match text_baseline {
                    CanvasTextBaseline::Top | CanvasTextBaseline::Hanging => *y + font_size * 0.82,
                    CanvasTextBaseline::Middle => *y + font_size * 0.32,
                    CanvasTextBaseline::Bottom | CanvasTextBaseline::Ideographic => {
                        *y - font_size * 0.18
                    }
                    CanvasTextBaseline::Alphabetic => *y,
                };
                let _ = writeln!(
                    out,
                    "BT {font_key} {:.2} Tf 0 Tr 1 0 0 1 {:.3} {:.3} Tm ({}) Tj ET",
                    font_size.max(1.0),
                    ox + aligned_x,
                    flip_y(oy + baseline_y_css),
                    escape_pdf_string(text)
                );
            }
            CanvasCommand::StrokeText {
                text,
                x,
                y,
                color,
                line_width,
                font_size,
                font_family,
                font_weight,
                text_align,
                text_baseline,
                ..
            } => {
                if text.is_empty() || color.a == 0 || *line_width <= 0.0 {
                    continue;
                }
                emit_alpha_state(out, ext_gstates, alpha_f(color.a));
                emit_stroke_rgb(out, *color);
                let _ = writeln!(out, "{:.3} w", line_width);
                let is_mono = font_family.to_ascii_lowercase().contains("mono")
                    || font_family.to_ascii_lowercase().contains("courier");
                let font_key = if is_mono {
                    "/F3"
                } else if *font_weight >= 600 {
                    "/F2"
                } else {
                    "/F1"
                };
                let metrics = crate::canvas2d::measure_canvas_text_metrics(
                    text,
                    *font_size,
                    font_family,
                    *font_weight,
                    false,
                );
                let aligned_x = match text_align {
                    CanvasTextAlign::Center => *x - metrics.width * 0.5,
                    CanvasTextAlign::Right | CanvasTextAlign::End => *x - metrics.width,
                    CanvasTextAlign::Left | CanvasTextAlign::Start => *x,
                };
                let baseline_y_css = match text_baseline {
                    CanvasTextBaseline::Top | CanvasTextBaseline::Hanging => *y + font_size * 0.82,
                    CanvasTextBaseline::Middle => *y + font_size * 0.32,
                    CanvasTextBaseline::Bottom | CanvasTextBaseline::Ideographic => {
                        *y - font_size * 0.18
                    }
                    CanvasTextBaseline::Alphabetic => *y,
                };
                let _ = writeln!(
                    out,
                    "BT {font_key} {:.2} Tf 1 Tr 1 0 0 1 {:.3} {:.3} Tm ({}) Tj ET",
                    font_size.max(1.0),
                    ox + aligned_x,
                    flip_y(oy + baseline_y_css),
                    escape_pdf_string(text)
                );
            }
        }
    }

    while save_depth > 0 {
        save_depth -= 1;
        let _ = writeln!(out, "Q");
    }
    let _ = writeln!(out, "Q");
}

fn emit_canvas_verbs_pdf(
    out: &mut String,
    verbs: &[crate::canvas2d::CanvasPathVerb],
    ox: f32,
    oy: f32,
) -> bool {
    use crate::canvas2d::CanvasPathVerb;

    let mut emitted = false;
    let mut cur_x = 0.0_f32;
    let mut cur_y = 0.0_f32;
    let mut has_point = false;

    for verb in verbs {
        match *verb {
            CanvasPathVerb::MoveTo(x, y) => {
                let px = ox + x;
                let py = -(oy + y);
                let _ = writeln!(out, "{px:.3} {py:.3} m");
                cur_x = px;
                cur_y = py;
                has_point = true;
                emitted = true;
            }
            CanvasPathVerb::LineTo(x, y) => {
                let px = ox + x;
                let py = -(oy + y);
                if !has_point {
                    let _ = writeln!(out, "{px:.3} {py:.3} m");
                } else {
                    let _ = writeln!(out, "{px:.3} {py:.3} l");
                }
                cur_x = px;
                cur_y = py;
                has_point = true;
                emitted = true;
            }
            CanvasPathVerb::QuadraticCurveTo { cpx, cpy, x, y } => {
                let qx = ox + cpx;
                let qy = -(oy + cpy);
                let ex = ox + x;
                let ey = -(oy + y);
                if !has_point {
                    cur_x = qx;
                    cur_y = qy;
                    let _ = writeln!(out, "{cur_x:.3} {cur_y:.3} m");
                    has_point = true;
                }
                // Exact quadratic-to-cubic Bezier degree elevation.
                let c1x = cur_x + (2.0 / 3.0) * (qx - cur_x);
                let c1y = cur_y + (2.0 / 3.0) * (qy - cur_y);
                let c2x = ex + (2.0 / 3.0) * (qx - ex);
                let c2y = ey + (2.0 / 3.0) * (qy - ey);
                let _ = writeln!(out, "{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {ex:.3} {ey:.3} c");
                cur_x = ex;
                cur_y = ey;
                emitted = true;
            }
            CanvasPathVerb::BezierCurveTo {
                cp1x,
                cp1y,
                cp2x,
                cp2y,
                x,
                y,
            } => {
                let c1x = ox + cp1x;
                let c1y = -(oy + cp1y);
                let c2x = ox + cp2x;
                let c2y = -(oy + cp2y);
                let ex = ox + x;
                let ey = -(oy + y);
                if !has_point {
                    let _ = writeln!(out, "{c1x:.3} {c1y:.3} m");
                    has_point = true;
                }
                let _ = writeln!(out, "{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {ex:.3} {ey:.3} c");
                cur_x = ex;
                cur_y = ey;
                emitted = true;
            }
            CanvasPathVerb::Arc {
                cx,
                cy,
                radius,
                start_angle,
                end_angle,
                counter_clockwise,
            } => {
                if radius <= 0.0 {
                    continue;
                }
                let mut sweep = end_angle - start_angle;
                if counter_clockwise {
                    while sweep > 0.0 {
                        sweep -= std::f32::consts::TAU;
                    }
                    if sweep < -std::f32::consts::TAU {
                        sweep = -std::f32::consts::TAU;
                    }
                } else {
                    while sweep < 0.0 {
                        sweep += std::f32::consts::TAU;
                    }
                    if sweep > std::f32::consts::TAU {
                        sweep = std::f32::consts::TAU;
                    }
                }
                let segs = ((sweep.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize).max(1);
                let step = sweep / segs as f32;
                let alpha = (4.0 / 3.0) * (step * 0.25).tan();
                let sx = ox + cx + radius * start_angle.cos();
                let sy = -(oy + cy + radius * start_angle.sin());
                if !has_point {
                    let _ = writeln!(out, "{sx:.3} {sy:.3} m");
                    has_point = true;
                } else {
                    let _ = writeln!(out, "{sx:.3} {sy:.3} l");
                }
                for i in 0..segs {
                    let a0 = start_angle + step * i as f32;
                    let a1 = start_angle + step * (i + 1) as f32;
                    let (s0, c0) = a0.sin_cos();
                    let (s1, c1) = a1.sin_cos();
                    let p0x = ox + cx + radius * c0;
                    let p0y = -(oy + cy + radius * s0);
                    let p1x = ox + cx + radius * c1;
                    let p1y = -(oy + cy + radius * s1);
                    let c1x = p0x - alpha * radius * s0;
                    let c1y = p0y - alpha * radius * c0;
                    let c2x = p1x + alpha * radius * s1;
                    let c2y = p1y + alpha * radius * c1;
                    let _ = writeln!(
                        out,
                        "{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {p1x:.3} {p1y:.3} c"
                    );
                    cur_x = p1x;
                    cur_y = p1y;
                }
                emitted = true;
            }
            CanvasPathVerb::Close => {
                if has_point {
                    let _ = writeln!(out, "h");
                }
            }
        }
    }

    emitted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas2d::{Canvas2DContext, CanvasLineCap, CanvasLineJoin};

    #[test]
    fn pdf_export_emits_native_vector_operators_for_draw_canvas2d() {
        let mut ctx = Canvas2DContext::new(300.0, 200.0);
        ctx.set_css_var("--trace", "#22c55e");
        assert!(ctx.set_fill_style_str("var(--trace, #ff0000)"));
        ctx.fill_rect(10.0, 12.0, 80.0, 40.0);

        ctx.save();
        ctx.set_line_cap(CanvasLineCap::Round);
        ctx.set_line_join(CanvasLineJoin::Bevel);
        ctx.set_line_dash(&[6.0, 3.0]);
        ctx.set_stroke_style(Color::rgb(56, 189, 248));
        ctx.set_line_width(2.5);
        ctx.begin_path();
        ctx.move_to(20.0, 80.0);
        ctx.quadratic_curve_to(90.0, 20.0, 160.0, 80.0);
        ctx.arc(160.0, 110.0, 20.0, 0.0, std::f32::consts::PI, false);
        ctx.close_path();
        ctx.stroke();
        ctx.restore();

        ctx.set_font("bold 14px monospace");
        ctx.set_fill_style(Color::rgb(255, 255, 255));
        ctx.fill_text("VECTOR OK", 25.0, 170.0);

        let mut dl = DisplayList::new();
        dl.push(DrawCommand::DrawCanvas2D {
            bounds: Rect::new(15.0, 25.0, 300.0, 200.0),
            commands: ctx.finish(),
        });

        let opts = PdfExportOptions {
            compress_streams: false,
            ..Default::default()
        };
        let pdf_bytes = export_display_list_to_pdf(&dl, 400.0, 300.0, &opts);
        let text = String::from_utf8_lossy(&pdf_bytes);

        assert!(text.starts_with("%PDF-1.7"));
        assert!(text.contains("re W n"), "Canvas2D must emit viewport clip");
        assert!(text.contains("re f"), "Canvas2D FillRect must emit re f");
        assert!(text.contains("1 J"), "Round line cap must emit 1 J");
        assert!(text.contains("2 j"), "Bevel line join must emit 2 j");
        assert!(
            text.contains("[6.000 3.000] 0.000 d"),
            "Dash pattern must emit d"
        );
        assert!(
            text.contains(" c\n"),
            "Quadratic/Arc curves must emit cubic c operators"
        );
        assert!(text.contains("h\n"), "ClosePath must emit h");
        assert!(
            text.contains("/F3 14.00 Tf"),
            "Monospace text must select /F3"
        );
        assert!(text.contains("(VECTOR OK) Tj ET"), "FillText must emit Tj");
    }
}
