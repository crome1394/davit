//! Contact photos. Anything uploaded through the web UI is decoded and
//! written out again as a plain JPEG, so only pixels survive: no metadata,
//! no odd formats, nothing a browser could treat as other than an image.

use std::io::Cursor;

use image::{ImageFormat, ImageReader, Limits};

/// Longest side of a stored photo, in pixels.
const MAX_SIDE: u32 = 720;

pub fn normalize(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    // Bounds what a hostile or huge file can make the server allocate.
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| "That file is not a picture Davit can read (use JPEG, PNG, WebP or GIF).".to_string())?;
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
        img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let mut out = Vec::new();
    let rgb = img.to_rgb8();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The content type to serve a stored photo with, if it really is one of
/// the image formats browsers show. Photos that arrive by sync are stored as
/// sent, so they are checked here rather than trusted.
pub fn safe_type(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP => Some("image/webp"),
        ImageFormat::Bmp => Some("image/bmp"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_and_re_encodes() {
        let big = image::RgbImage::from_pixel(1600, 800, image::Rgb([200, 30, 30]));
        let mut png = Vec::new();
        big.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        let jpeg = normalize(&png).unwrap();
        assert_eq!(safe_type(&jpeg), Some("image/jpeg"));
        let back = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((back.width(), back.height()), (720, 360));
    }

    #[test]
    fn refuses_what_is_not_an_image() {
        assert!(normalize(b"<svg xmlns='http://www.w3.org/2000/svg'><script>1</script></svg>").is_err());
        assert!(safe_type(b"<svg></svg>").is_none());
        assert!(safe_type(b"").is_none());
    }
}
