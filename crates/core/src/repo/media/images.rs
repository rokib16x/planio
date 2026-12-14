//! Image processing for uploads (crate `image`).
//!
//! [`process`] decodes with size limits (so a decompression bomb is refused
//! before it is allocated), applies the EXIF orientation, optionally crops and
//! downscales, and re-encodes. Re-encoding drops every metadata block (EXIF
//! with GPS positions, XMP, ICC comments), so what is stored and served is just
//! pixels. Animated GIF/WebP keep their original bytes (WebP minus its EXIF/XMP
//! chunks) and are thumbnailed from the first frame.
//!
//! Thumbnails are bounding boxes from [`ImageLimits::thumbnail_sizes`]
//! (default 64/256/1024 px), only for sizes smaller than the image, encoded as
//! WebP (lossless) or JPEG for opaque images when that is smaller.

use std::io::Cursor;

use image::{
    AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{
        gif::GifDecoder, jpeg::JpegEncoder, png::PngEncoder, webp::WebPDecoder, webp::WebPEncoder,
    },
    imageops::FilterType,
    metadata::Orientation,
};

use super::{config::ImageLimits, detect};
use crate::{Error, Result};

/// A crop rectangle in the (auto-oriented) image's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Default)]
pub struct ProcessOptions {
    /// Crop to this rectangle first (clamped to the image).
    pub crop: Option<CropRect>,
    /// Make the result square (center crop when no `crop` is given).
    pub square: bool,
    /// Downscale so the longest side is at most this; the result is then
    /// stored compactly (JPEG when opaque, PNG otherwise).
    pub max_side: Option<u32>,
}

/// Encoded image bytes.
#[derive(Debug, Clone)]
pub struct Encoded {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    pub content_type: &'static str,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct ProcessedImage {
    /// What to store as the original (sanitized, full size unless cropped or
    /// downscaled by the options).
    pub original: Encoded,
    pub animated: bool,
    /// `(bounding box, image)`, smallest first.
    pub thumbnails: Vec<(u32, Encoded)>,
}

fn invalid(e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("the image could not be read: {e}"))
}

fn too_large(limits: &ImageLimits) -> Error {
    Error::Invalid(format!(
        "the image is too large (at most {} megapixels and {} px per side)",
        limits.max_pixels / 1_000_000,
        limits.max_dimension
    ))
}

fn decoder_limits(limits: &ImageLimits) -> Limits {
    let mut l = Limits::default();
    l.max_image_width = Some(limits.max_dimension);
    l.max_image_height = Some(limits.max_dimension);
    // RGBA16 of the largest image plus a working copy.
    l.max_alloc = Some(limits.max_pixels.saturating_mul(8).saturating_mul(2));
    l
}

/// Image size and type without decoding pixels.
pub fn dimensions(bytes: &[u8], limits: &ImageLimits) -> Result<(u32, u32)> {
    let format = format_of(bytes)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decoder_limits(limits));
    reader.into_dimensions().map_err(invalid)
}

fn format_of(bytes: &[u8]) -> Result<ImageFormat> {
    match detect::image_type(bytes).map(|(ext, _)| ext) {
        Some("png") => Ok(ImageFormat::Png),
        Some("jpg") => Ok(ImageFormat::Jpeg),
        Some("gif") => Ok(ImageFormat::Gif),
        Some("webp") => Ok(ImageFormat::WebP),
        _ => Err(Error::Invalid(
            "unsupported image type: use PNG, JPEG, GIF or WebP".into(),
        )),
    }
}

fn is_animated(bytes: &[u8], format: ImageFormat, limits: &ImageLimits) -> Result<bool> {
    Ok(match format {
        ImageFormat::Gif => {
            let mut d = GifDecoder::new(Cursor::new(bytes)).map_err(invalid)?;
            d.set_limits(decoder_limits(limits)).map_err(invalid)?;
            d.into_frames().take(2).filter(|f| f.is_ok()).count() > 1
        }
        ImageFormat::WebP => WebPDecoder::new(Cursor::new(bytes))
            .map_err(invalid)?
            .has_animation(),
        _ => false,
    })
}

/// Decode, auto-orient, crop/scale and re-encode; see the module docs.
pub fn process(
    bytes: &[u8],
    limits: &ImageLimits,
    opts: &ProcessOptions,
) -> Result<ProcessedImage> {
    let format = format_of(bytes)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decoder_limits(limits));
    let mut decoder = reader.into_decoder().map_err(|e| match e {
        image::ImageError::Limits(_) => too_large(limits),
        e => invalid(e),
    })?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return Err(invalid("empty image"));
    }
    if u64::from(w) * u64::from(h) > limits.max_pixels
        || w > limits.max_dimension
        || h > limits.max_dimension
    {
        return Err(too_large(limits));
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| match e {
        image::ImageError::Limits(_) => too_large(limits),
        e => invalid(e),
    })?;
    img.apply_orientation(orientation);
    let animated = is_animated(bytes, format, limits)?;

    let transformed = opts.crop.is_some() || opts.square || opts.max_side.is_some();
    if let Some(c) = opts.crop {
        let x = c.x.min(img.width() - 1);
        let y = c.y.min(img.height() - 1);
        let cw = c.width.clamp(1, img.width() - x);
        let ch = c.height.clamp(1, img.height() - y);
        img = img.crop_imm(x, y, cw, ch);
    }
    if opts.square && img.width() != img.height() {
        let side = img.width().min(img.height());
        let x = (img.width() - side) / 2;
        let y = (img.height() - side) / 2;
        img = img.crop_imm(x, y, side, side);
    }
    if let Some(max) = opts.max_side
        && img.width().max(img.height()) > max
    {
        img = img.resize(max, max, FilterType::Lanczos3);
    }

    let original = if animated && !transformed {
        // Keep the animation; only metadata chunks are removed.
        let (ext, content_type) = detect::image_type(bytes).unwrap_or(("gif", "image/gif"));
        let kept = if format == ImageFormat::WebP {
            strip_webp_metadata(bytes)
        } else {
            bytes.to_vec()
        };
        Encoded {
            bytes: kept,
            ext,
            content_type,
            width: img.width(),
            height: img.height(),
        }
    } else if transformed {
        encode_compact(&img)?
    } else {
        encode_like(&img, format)?
    };

    let longest = img.width().max(img.height());
    let mut thumbnails = Vec::new();
    for &size in &limits.thumbnail_sizes {
        if size >= longest {
            continue;
        }
        let t = img.thumbnail(size, size);
        thumbnails.push((size, encode_thumbnail(&t)?));
    }
    Ok(ProcessedImage {
        original,
        animated: animated && !transformed,
        thumbnails,
    })
}

fn encoded(img: &DynamicImage, bytes: Vec<u8>, ext: &'static str, ct: &'static str) -> Encoded {
    Encoded {
        bytes,
        ext,
        content_type: ct,
        width: img.width(),
        height: img.height(),
    }
}

fn png(img: &DynamicImage) -> Result<Encoded> {
    let mut out = Vec::new();
    let img8 = to_8bit(img);
    img8.write_with_encoder(PngEncoder::new(&mut out))
        .map_err(invalid)?;
    Ok(encoded(img, out, "png", "image/png"))
}

fn jpeg(img: &DynamicImage, quality: u8) -> Result<Encoded> {
    let mut out = Vec::new();
    let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
    rgb.write_with_encoder(JpegEncoder::new_with_quality(&mut out, quality))
        .map_err(invalid)?;
    Ok(encoded(img, out, "jpg", "image/jpeg"))
}

fn webp(img: &DynamicImage) -> Result<Encoded> {
    let mut out = Vec::new();
    let img8 = if img.has_alpha() {
        DynamicImage::ImageRgba8(img.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(img.to_rgb8())
    };
    img8.write_with_encoder(WebPEncoder::new_lossless(&mut out))
        .map_err(invalid)?;
    Ok(encoded(img, out, "webp", "image/webp"))
}

fn to_8bit(img: &DynamicImage) -> DynamicImage {
    match img {
        DynamicImage::ImageLuma8(_)
        | DynamicImage::ImageLumaA8(_)
        | DynamicImage::ImageRgb8(_)
        | DynamicImage::ImageRgba8(_) => img.clone(),
        _ if img.has_alpha() => DynamicImage::ImageRgba8(img.to_rgba8()),
        _ => DynamicImage::ImageRgb8(img.to_rgb8()),
    }
}

/// Same format as the upload (static GIFs become PNG).
fn encode_like(img: &DynamicImage, format: ImageFormat) -> Result<Encoded> {
    match format {
        ImageFormat::Jpeg => jpeg(img, 90),
        ImageFormat::WebP => webp(img),
        _ => png(img),
    }
}

/// Avatars, icons and covers: JPEG when opaque, PNG otherwise.
fn encode_compact(img: &DynamicImage) -> Result<Encoded> {
    if has_transparency(img) {
        png(img)
    } else {
        jpeg(img, 88)
    }
}

fn encode_thumbnail(img: &DynamicImage) -> Result<Encoded> {
    let w = webp(img)?;
    if has_transparency(img) {
        return Ok(w);
    }
    let j = jpeg(img, 82)?;
    Ok(if j.bytes.len() < w.bytes.len() { j } else { w })
}

fn has_transparency(img: &DynamicImage) -> bool {
    img.has_alpha() && img.to_rgba8().pixels().any(|p| p.0[3] < 255)
}

/// A favicon (ICO, PNG, JPEG, GIF or WebP) as a PNG of at most 64 px.
pub fn favicon(bytes: &[u8], limits: &ImageLimits) -> Result<Encoded> {
    let format = if bytes.starts_with(&[0, 0, 1, 0]) {
        ImageFormat::Ico
    } else {
        format_of(bytes)?
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decoder_limits(limits));
    let img = reader.decode().map_err(invalid)?;
    let img = if img.width().max(img.height()) > 64 {
        img.thumbnail(64, 64)
    } else {
        img
    };
    png(&img)
}

/// Remove `EXIF` and `XMP ` chunks from a WebP (RIFF) file and clear their
/// flags in `VP8X`. Malformed input is returned unchanged.
pub fn strip_webp_metadata(bytes: &[u8]) -> Vec<u8> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(b"RIFF\0\0\0\0WEBP");
    let mut i = 12;
    while i + 8 <= bytes.len() {
        let tag = &bytes[i..i + 4];
        let len =
            u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        let end = i + 8 + len + (len & 1);
        if i + 8 + len > bytes.len() {
            return bytes.to_vec();
        }
        if tag != b"EXIF" && tag != b"XMP " {
            let start = out.len();
            out.extend_from_slice(&bytes[i..end.min(bytes.len())]);
            if tag == b"VP8X" && out.len() > start + 8 {
                out[start + 8] &= !(0x08 | 0x04);
            }
        }
        i = end;
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use image::{Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};

    use super::*;

    pub(crate) fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 120])
        }));
        let mut out = Vec::new();
        img.write_with_encoder(PngEncoder::new(&mut out)).unwrap();
        out
    }

    /// A JPEG with an EXIF block (orientation 6 = rotate 90° clockwise, and a
    /// GPS-looking string) inserted after SOI.
    pub(crate) fn jpeg_with_exif(w: u32, h: u32) -> Vec<u8> {
        let img =
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30])));
        let mut jpg = Vec::new();
        img.write_with_encoder(JpegEncoder::new_with_quality(&mut jpg, 90))
            .unwrap();
        // TIFF (big endian): one IFD entry, Orientation (0x0112) SHORT = 6.
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend_from_slice(&[0, 1]); // entries
        tiff.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0]);
        tiff.extend_from_slice(&[0, 0, 0, 0]); // next IFD
        tiff.extend_from_slice(b"GPSLatitude 52.5200N 13.4050E secret-location");
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let len = (app1.len() + 2) as u16;
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpg[2..]);
        out
    }

    fn contains(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn strips_exif_and_orients() {
        let src = jpeg_with_exif(40, 20);
        assert!(contains(&src, b"secret-location"));
        let p = process(&src, &ImageLimits::default(), &ProcessOptions::default()).unwrap();
        assert_eq!(p.original.content_type, "image/jpeg");
        assert!(!contains(&p.original.bytes, b"Exif"));
        assert!(!contains(&p.original.bytes, b"secret-location"));
        // Rotated by the EXIF orientation.
        assert_eq!((p.original.width, p.original.height), (20, 40));
        let back = image::load_from_memory(&p.original.bytes).unwrap();
        assert_eq!((back.width(), back.height()), (20, 40));
        // Small image: only the sizes below it.
        assert_eq!(p.thumbnails.len(), 0);
    }

    #[test]
    fn thumbnails_are_sized() {
        let src = png_bytes(2000, 1000);
        let p = process(&src, &ImageLimits::default(), &ProcessOptions::default()).unwrap();
        assert_eq!(p.original.ext, "png");
        assert_eq!((p.original.width, p.original.height), (2000, 1000));
        let sizes: Vec<_> = p
            .thumbnails
            .iter()
            .map(|(s, e)| (*s, e.width, e.height))
            .collect();
        assert_eq!(
            sizes,
            vec![(64, 64, 32), (256, 256, 128), (1024, 1024, 512)]
        );
        for (_, t) in &p.thumbnails {
            let d = image::load_from_memory(&t.bytes).unwrap();
            assert_eq!((d.width(), d.height()), (t.width, t.height));
            assert!(t.content_type == "image/webp" || t.content_type == "image/jpeg");
        }
    }

    #[test]
    fn square_crop_and_downscale() {
        let src = png_bytes(900, 600);
        let opts = ProcessOptions {
            crop: Some(CropRect {
                x: 100,
                y: 50,
                width: 500,
                height: 520,
            }),
            square: true,
            max_side: Some(256),
        };
        let p = process(&src, &ImageLimits::default(), &opts).unwrap();
        assert_eq!((p.original.width, p.original.height), (256, 256));
        assert_eq!(p.original.content_type, "image/jpeg");
        assert_eq!(p.thumbnails.len(), 1); // 64 only
    }

    #[test]
    fn refuses_oversize_and_malformed() {
        let limits = ImageLimits {
            max_pixels: 10_000,
            max_dimension: 500,
            thumbnail_sizes: vec![64],
        };
        assert!(process(&png_bytes(200, 100), &limits, &ProcessOptions::default()).is_err());
        assert!(process(&png_bytes(600, 10), &limits, &ProcessOptions::default()).is_err());
        assert!(process(&png_bytes(100, 100), &limits, &ProcessOptions::default()).is_ok());
        let mut truncated = png_bytes(100, 100);
        truncated.truncate(60);
        assert!(process(&truncated, &limits, &ProcessOptions::default()).is_err());
        assert!(
            process(
                b"\x89PNG\r\n\x1a\nnot a png",
                &limits,
                &ProcessOptions::default()
            )
            .is_err()
        );
        assert!(process(b"<svg/>", &limits, &ProcessOptions::default()).is_err());
    }

    #[test]
    fn animated_gif_keeps_original() {
        let mut gif = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut gif);
            let frames = (0..3)
                .map(|i| Frame::new(RgbaImage::from_pixel(300, 200, Rgba([i * 80, 10, 10, 255]))));
            enc.encode_frames(frames).unwrap();
        }
        let p = process(&gif, &ImageLimits::default(), &ProcessOptions::default()).unwrap();
        assert!(p.animated);
        assert_eq!(p.original.bytes, gif);
        assert_eq!(p.original.content_type, "image/gif");
        assert_eq!(p.thumbnails.len(), 2); // 64 and 256
        let t = image::load_from_memory(&p.thumbnails[1].1.bytes).unwrap();
        assert_eq!((t.width(), t.height()), (256, 171));
    }

    #[test]
    fn webp_metadata_chunks_removed() {
        let mut w = b"RIFF\0\0\0\0WEBP".to_vec();
        let chunk = |tag: &[u8], data: &[u8]| {
            let mut c = tag.to_vec();
            c.extend_from_slice(&(data.len() as u32).to_le_bytes());
            c.extend_from_slice(data);
            if data.len() % 2 == 1 {
                c.push(0);
            }
            c
        };
        w.extend(chunk(b"VP8X", &[0x0C, 0, 0, 0, 1, 0, 0, 1, 0, 0]));
        w.extend(chunk(b"ANIM", &[0; 6]));
        w.extend(chunk(b"EXIF", b"GPS secret"));
        w.extend(chunk(b"XMP ", b"<x/>"));
        let n = (w.len() - 8) as u32;
        w[4..8].copy_from_slice(&n.to_le_bytes());
        let s = strip_webp_metadata(&w);
        assert!(!contains(&s, b"EXIF") && !contains(&s, b"GPS secret") && !contains(&s, b"XMP "));
        assert!(contains(&s, b"ANIM"));
        assert_eq!(s[20] & 0x0C, 0);
        assert_eq!(
            u32::from_le_bytes([s[4], s[5], s[6], s[7]]) as usize,
            s.len() - 8
        );
    }
}
