//! Pure-Rust Vector PDF 1.7 Exporter directly from `strata_render::compositor::DisplayList`.
//!
//! Compiles rectangles, cubic-Bezier rounded rects, borders, gradients, vector SVG paths,
//! text runs, embedded RGB/RGBA images, transforms, opacity states, and clip regions directly
//! into spec-compliant PDF 1.7 bytes with exact `xref` byte offsets and optional `FlateDecode`
//! compression (using `miniz_oxide`, zero extra crates).

mod canvas2d;
mod document;
mod ops;
#[cfg(test)]
mod tests;

use crate::compositor::{DisplayList, DrawCommand};
use std::fmt::Write as _;
use strata_style::types::FontWeight;

use canvas2d::emit_canvas2d_pdf_commands;
use document::assemble_pdf_document;
use ops::{
    emit_alpha_state, emit_fill_rgb, emit_rounded_rect_path, emit_stroke_rgb, escape_pdf_string,
    svg_path_to_pdf_ops,
};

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

pub(super) struct PdfImageObject {
    pub(super) name: String,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) rgb_bytes: Vec<u8>,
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
