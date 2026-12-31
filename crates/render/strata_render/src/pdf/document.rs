use std::fmt::Write as _;

use super::ops::escape_pdf_string;
use super::{PdfExportOptions, PdfImageObject};

pub(super) fn assemble_pdf_document(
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
