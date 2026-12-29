//! Pictures placed on a page: loading for the preview and embedding in the saved PDF.

use std::io::Cursor;
use std::path::Path;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use image::{DynamicImage, ImageFormat};
use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use serde::Serialize;

use crate::converter::image_pipeline::load_image_exif_normalized;
use crate::error::{Result, ShiftDeckError};

/// Longest side kept, enough for a full page at about 220 DPI.
const MAX_SIDE_PX: u32 = 2400;
const MAX_DATA_URL_BYTES: usize = 64 * 1024 * 1024;
const JPEG_PREFIX: &str = "data:image/jpeg;base64,";
const PNG_PREFIX: &str = "data:image/png;base64,";

#[derive(Debug, Clone, Serialize)]
pub struct Picture {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
}

/// Loads an image upright and at a reasonable size: PNG when transparent, JPEG otherwise.
pub fn load_picture(path: &Path) -> Result<Picture> {
    let mut img = load_image_exif_normalized(path)?;
    if img.width().max(img.height()) > MAX_SIDE_PX {
        img = img.resize(MAX_SIDE_PX, MAX_SIDE_PX, image::imageops::FilterType::Lanczos3);
    }
    let transparent = img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p[3] < 255);
    let (prefix, bytes) = if transparent {
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img.to_rgba8())
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| ShiftDeckError::Image(format!("Codifica PNG fallita: {e}")))?;
        (PNG_PREFIX, out)
    } else {
        (JPEG_PREFIX, encode_jpeg(&img, 90)?)
    };
    Ok(Picture {
        data_url: format!("{prefix}{}", BASE64.encode(bytes)),
        width: img.width(),
        height: img.height(),
    })
}

/// Compresses an image as JPEG.
pub(super) fn encode_jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&img.to_rgb8())
        .map_err(|e| ShiftDeckError::Image(format!("Codifica JPG fallita: {e}")))?;
    Ok(out)
}

/// Adds a picture made by [`load_picture`] to the document as an image XObject.
pub(super) fn embed_picture(doc: &mut Document, data_url: &str) -> Result<ObjectId> {
    let invalid = || ShiftDeckError::Image("Immagine non valida".into());
    if data_url.len() > MAX_DATA_URL_BYTES {
        return Err(ShiftDeckError::Image("Immagine troppo grande".into()));
    }
    let (format, encoded) = if let Some(rest) = data_url.strip_prefix(JPEG_PREFIX) {
        (ImageFormat::Jpeg, rest)
    } else if let Some(rest) = data_url.strip_prefix(PNG_PREFIX) {
        (ImageFormat::Png, rest)
    } else {
        return Err(invalid());
    };
    let bytes = BASE64.decode(encoded).map_err(|_| invalid())?;
    let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE_PX);
    limits.max_image_height = Some(MAX_SIDE_PX);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| invalid())?;
    let (width, height) = (img.width() as i64, img.height() as i64);

    let mut dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => width,
        "Height" => height,
        "ColorSpace" => "DeviceRGB",
        "BitsPerComponent" => 8,
    };
    if format == ImageFormat::Jpeg && img.color() == image::ColorType::Rgb8 {
        dict.set("Filter", "DCTDecode");
        return Ok(doc.add_object(Stream::new(dict, bytes).with_compression(false)));
    }

    let compressed = |mut stream: Stream| {
        stream
            .compress()
            .map_err(|e| ShiftDeckError::Pdf(format!("Compressione immagine fallita: {e}")))?;
        Ok::<_, ShiftDeckError>(stream)
    };
    let rgba = img.to_rgba8();
    let mask = compressed(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => width,
            "Height" => height,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
        },
        rgba.pixels().map(|p| p[3]).collect(),
    ))?;
    let mask_id = doc.add_object(mask);
    dict.set("SMask", Object::Reference(mask_id));
    let pixels = rgba.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let stream = compressed(Stream::new(dict, pixels))?;
    Ok(doc.add_object(stream))
}
