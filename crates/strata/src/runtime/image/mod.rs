//! Image decoding, base64 data URI handling, SVG path conversion, and screenshots.

mod decode;
mod svg_collect;
mod svg_gradients;

#[allow(unused_imports)]
pub(crate) use decode::{
    data_uri_base64_payload, decode_base64, decode_local_file_uri, load_img_resource,
    png_dimensions,
};
