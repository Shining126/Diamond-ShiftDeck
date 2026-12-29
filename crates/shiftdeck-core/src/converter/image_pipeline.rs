//! Offline image conversion pipeline:
//! - Safe memory decoding with decompression-bomb limits (`MAX_DECODE_ALLOC_BYTES`).
//! - Full EXIF Orientation normalization (tags 1..=8) before resize or PDF embedding.
//! - High-speed Lanczos3 SIMD resizing via `fast_image_resize`.
//! - Optional lossless PNG optimization (`oxipng`) and alpha-to-white compositing for JPG.

use std::io::Cursor;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, GenericImageView, ImageFormat, ImageReader, Limits, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::error::{Result, ShiftDeckError};
use crate::fs_safe::{non_destructive_path, read_all_release_handle, write_bytes_atomic};

/// Hard decode cap (512 MiB / 32768px per side) to protect against malicious decompression bombs.
const MAX_IMAGE_DIM: u32 = 32_768;
const MAX_DECODE_ALLOC_BYTES: u64 = 512 * 1024 * 1024;

/// Decodes an image, refusing sizes that would exhaust the memory.
fn decode_image_bounded(bytes: &[u8], path: &Path) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ShiftDeckError::Image(format!("Formato immagine non riconosciuto ({}): {e}", path.display())))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|e| ShiftDeckError::Image(format!("Decodifica {} fallita: {e}", path.display())))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormatOut {
    Png,
    Jpg,
    Webp,
    Bmp,
    Tiff,
    Ico,
}

impl ImageFormatOut {
    /// File extension of the format.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
            Self::Webp => "webp",
            Self::Bmp => "bmp",
            Self::Tiff => "tiff",
            Self::Ico => "ico",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageInfo {
    pub path: String,
    pub file_size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub exif_orientation: u32,
    pub has_alpha: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageConvertOptions {
    pub format: ImageFormatOut,
    /// Quality 1..=100 for JPG.
    pub quality: u8,
    /// Optional target maximum width/height preserving aspect ratio.
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    /// Apply lossless `oxipng` optimization when outputting PNG.
    pub optimize_png: bool,
    pub overwrite: bool,
}

impl Default for ImageConvertOptions {
    fn default() -> Self {
        Self {
            format: ImageFormatOut::Png,
            quality: 90,
            max_width: None,
            max_height: None,
            optimize_png: false,
            overwrite: false,
        }
    }
}

/// Reads EXIF Orientation tag (1..=8) from raw image bytes. Returns 1 (normal) if absent.
pub fn detect_exif_orientation(bytes: &[u8]) -> u32 {
    let mut cursor = Cursor::new(bytes);
    let Ok(exif) = exif::Reader::new().read_from_container(&mut cursor) else {
        return 1;
    };
    exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .filter(|&v| (1..=8).contains(&v))
        .unwrap_or(1)
}

/// Applies the EXIF Orientation transform so pixel orientation matches what the user sees.
pub fn apply_exif_orientation(img: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// Loads an image into memory (releasing the Windows handle immediately) and applies
/// EXIF orientation normalization before any resizing or PDF embedding.
pub fn load_image_exif_normalized(path: &Path) -> Result<DynamicImage> {
    let bytes = read_all_release_handle(path)?;
    let orientation = detect_exif_orientation(&bytes);
    let decoded = decode_image_bounded(&bytes, path)?;
    Ok(apply_exif_orientation(decoded, orientation))
}

/// Reads size and format of an image.
pub fn inspect_image(path: &Path) -> Result<ImageInfo> {
    let bytes = read_all_release_handle(path)?;
    let file_size_bytes = bytes.len() as u64;
    let exif_orientation = detect_exif_orientation(&bytes);
    let decoded = decode_image_bounded(&bytes, path)?;
    let normalized = apply_exif_orientation(decoded, exif_orientation);
    let (width, height) = normalized.dimensions();
    let has_alpha = normalized.color().has_alpha();

    Ok(ImageInfo {
        path: path.to_string_lossy().into_owned(),
        file_size_bytes,
        width,
        height,
        exif_orientation,
        has_alpha,
    })
}

/// High-performance SIMD resize preserving aspect ratio via `fast_image_resize`.
fn resize_if_requested(
    img: DynamicImage,
    max_width: Option<u32>,
    max_height: Option<u32>,
) -> Result<DynamicImage> {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 {
        return Ok(img);
    }

    let scale_w = max_width
        .filter(|&mw| mw > 0 && src_w > mw)
        .map(|mw| mw as f64 / src_w as f64)
        .unwrap_or(1.0);
    let scale_h = max_height
        .filter(|&mh| mh > 0 && src_h > mh)
        .map(|mh| mh as f64 / src_h as f64)
        .unwrap_or(1.0);
    let scale = scale_w.min(scale_h);

    if scale >= 1.0 {
        return Ok(img);
    }

    let dst_w = ((src_w as f64 * scale).round() as u32).max(1);
    let dst_h = ((src_h as f64 * scale).round() as u32).max(1);

    let rgba = img.to_rgba8();
    let src_image = FirImage::from_vec_u8(src_w, src_h, rgba.into_raw(), PixelType::U8x4)
        .map_err(|e| ShiftDeckError::Image(format!("Buffer resize sorgente non valido: {e}")))?;
    let mut dst_image = FirImage::new(dst_w, dst_h, PixelType::U8x4);

    let mut resizer = Resizer::new();
    let opts = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(fast_image_resize::FilterType::Lanczos3));
    resizer
        .resize(&src_image, &mut dst_image, Some(&opts))
        .map_err(|e| ShiftDeckError::Image(format!("Ridimensionamento fallito: {e}")))?;

    let out_rgba = RgbaImage::from_raw(dst_w, dst_h, dst_image.into_vec())
        .ok_or_else(|| ShiftDeckError::Image("Buffer resize destinazione non valido".into()))?;
    Ok(DynamicImage::ImageRgba8(out_rgba))
}

/// Converts a single image with EXIF normalization, optional SIMD resize, optional oxipng
/// optimization, and atomic non-destructive write.
pub fn convert_image(
    input: &Path,
    output: &Path,
    options: &ImageConvertOptions,
) -> Result<PathBuf> {
    let img = load_image_exif_normalized(input)?;
    let mut img = resize_if_requested(img, options.max_width, options.max_height)?;

    // ICO requires max 256x256 dimensions.
    if options.format == ImageFormatOut::Ico && (img.width() > 256 || img.height() > 256) {
        img = resize_if_requested(img, Some(256), Some(256))?;
    }

    let mut encoded = Vec::new();
    match options.format {
        ImageFormatOut::Png => {
            img.write_to(&mut Cursor::new(&mut encoded), ImageFormat::Png)
                .map_err(|e| ShiftDeckError::Image(format!("Codifica PNG fallita: {e}")))?;
            if options.optimize_png {
                let mut oxi_opts = oxipng::Options::from_preset(2);
                oxi_opts.strip = oxipng::StripChunks::Safe;
                if let Ok(opt) = oxipng::optimize_from_memory(&encoded, &oxi_opts) {
                    if opt.len() < encoded.len() {
                        encoded = opt;
                    }
                }
            }
        }
        ImageFormatOut::Jpg => {
            // Composite transparent pixels over crisp white so PNG -> JPG never turns black.
            let rgb = flatten_alpha_on_white(&img);
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut encoded,
                options.quality.clamp(1, 100),
            );
            enc.encode_image(&rgb)
                .map_err(|e| ShiftDeckError::Image(format!("Codifica JPG fallita: {e}")))?;
        }
        ImageFormatOut::Webp => {
            img.write_to(&mut Cursor::new(&mut encoded), ImageFormat::WebP)
                .map_err(|e| ShiftDeckError::Image(format!("Codifica WebP fallita: {e}")))?;
        }
        ImageFormatOut::Bmp => {
            img.write_to(&mut Cursor::new(&mut encoded), ImageFormat::Bmp)
                .map_err(|e| ShiftDeckError::Image(format!("Codifica BMP fallita: {e}")))?;
        }
        ImageFormatOut::Tiff => {
            img.write_to(&mut Cursor::new(&mut encoded), ImageFormat::Tiff)
                .map_err(|e| ShiftDeckError::Image(format!("Codifica TIFF fallita: {e}")))?;
        }
        ImageFormatOut::Ico => {
            let _ = NonZeroU32::new(img.width());
            img.write_to(&mut Cursor::new(&mut encoded), ImageFormat::Ico)
                .map_err(|e| ShiftDeckError::Image(format!("Codifica ICO fallita: {e}")))?;
        }
    }

    let final_path = non_destructive_path(output, options.overwrite);
    write_bytes_atomic(&final_path, &encoded, options.overwrite)
}

/// Replaces transparency with white, for formats that do not support it.
fn flatten_alpha_on_white(img: &DynamicImage) -> image::RgbImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = image::RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = px[3] as f32 / 255.0;
        let inv = 1.0 - a;
        let r = (px[0] as f32 * a + 255.0 * inv).round().clamp(0.0, 255.0) as u8;
        let g = (px[1] as f32 * a + 255.0 * inv).round().clamp(0.0, 255.0) as u8;
        let b = (px[2] as f32 * a + 255.0 * inv).round().clamp(0.0, 255.0) as u8;
        rgb.put_pixel(x, y, image::Rgb([r, g, b]));
    }
    rgb
}

#[allow(dead_code)]
fn _check_image_view(img: &FirImage<'_>) {
    let _ = img.pixel_type();
}
