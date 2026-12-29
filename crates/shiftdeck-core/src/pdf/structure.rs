//! Structural (vector-preserving) PDF manipulation using `lopdf`.
//!
//! All operations in this module (merge, split, extract, rotate, reorder, delete, blank-page
//! insertion, and image-to-PDF bundling) modify PDF object trees directly so selectable text
//! and vector graphics are never rasterized or degraded.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};

use crate::converter::image_pipeline::load_image_exif_normalized;
use crate::error::{Result, ShiftDeckError};
use crate::fs_safe::{non_destructive_path, read_all_release_handle, write_bytes_atomic};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImagesToPdfMode {
    SinglePdf,
    SeparatePdfs,
}

/// Reads a PDF for structural changes.
pub(super) fn load_lopdf(path: &Path) -> Result<Document> {
    let bytes = read_all_release_handle(path)?;
    Document::load_mem(&bytes)
        .map_err(|e| ShiftDeckError::Pdf(format!("Impossibile caricare il PDF {}: {e}", path.display())))
}

/// Writes the PDF next to the target and then swaps them.
pub(super) fn save_lopdf_atomic(doc: &mut Document, output: &Path, overwrite: bool) -> Result<PathBuf> {
    let mut out_bytes = Vec::new();
    doc.save_to(&mut out_bytes)
        .map_err(|e| ShiftDeckError::Pdf(format!("Salvataggio PDF fallito: {e}")))?;
    let target = non_destructive_path(output, overwrite);
    write_bytes_atomic(&target, &out_bytes, overwrite)
}

/// Rotates selected 1-based pages (or all pages if `pages` is `None`) structurally
/// via `/Rotate` dictionary without rasterizing or losing selectable text.
pub fn pdf_rotate(
    input: &Path,
    output: &Path,
    degrees_delta: i32,
    pages: Option<&[u32]>,
    overwrite: bool,
) -> Result<PathBuf> {
    if degrees_delta % 90 != 0 {
        return Err(ShiftDeckError::InvalidArgument(
            "La rotazione deve essere un multiplo di 90 gradi".into(),
        ));
    }

    let mut doc = load_lopdf(input)?;
    let page_map = doc.get_pages();
    if page_map.is_empty() {
        return Err(ShiftDeckError::Pdf("Il PDF non contiene pagine".into()));
    }

    let targets: Vec<u32> = match pages {
        Some(list) if !list.is_empty() => {
            for &p in list {
                if !page_map.contains_key(&p) {
                    return Err(ShiftDeckError::InvalidArgument(format!(
                        "Pagina {p} non presente nel PDF"
                    )));
                }
            }
            list.to_vec()
        }
        _ => page_map.keys().copied().collect(),
    };

    for page_num in targets {
        if let Some(&page_id) = page_map.get(&page_num) {
            let current = inherited_rotation(&doc, page_id);
            let next = (current + degrees_delta).rem_euclid(360);
            if let Ok(dict) = doc.get_dictionary_mut(page_id) {
                dict.set("Rotate", Object::Integer(next as i64));
            }
        }
    }

    save_lopdf_atomic(&mut doc, output, overwrite)
}

/// Reorders pages of a PDF structurally according to `new_order` (1-based page indices).
pub fn pdf_reorder_pages(
    input: &Path,
    output: &Path,
    new_order: &[u32],
    overwrite: bool,
) -> Result<PathBuf> {
    let mut doc = load_lopdf(input)?;
    let page_map = doc.get_pages();
    if new_order.is_empty() {
        return Err(ShiftDeckError::InvalidArgument(
            "Il nuovo ordine pagine non può essere vuoto".into(),
        ));
    }

    let mut ordered_ids = Vec::with_capacity(new_order.len());
    for &p in new_order {
        let &id = page_map.get(&p).ok_or_else(|| {
            ShiftDeckError::InvalidArgument(format!("Pagina {p} non trovata nel PDF"))
        })?;
        ordered_ids.push(id);
    }

    set_page_tree(&mut doc, &ordered_ids)?;
    doc.prune_objects();
    save_lopdf_atomic(&mut doc, output, overwrite)
}

/// Deletes specified 1-based pages structurally from a PDF.
pub fn pdf_delete_pages(
    input: &Path,
    output: &Path,
    pages_to_delete: &[u32],
    overwrite: bool,
) -> Result<PathBuf> {
    let doc = load_lopdf(input)?;
    let page_map = doc.get_pages();
    let keep: Vec<u32> = page_map
        .keys()
        .copied()
        .filter(|p| !pages_to_delete.contains(p))
        .collect();
    if keep.is_empty() {
        return Err(ShiftDeckError::InvalidArgument(
            "Impossibile eliminare tutte le pagine del PDF".into(),
        ));
    }
    pdf_reorder_pages(input, output, &keep, overwrite)
}

/// Extracts specific 1-based pages into a new vector-preserved PDF.
pub fn pdf_extract_pages(
    input: &Path,
    output: &Path,
    pages_to_extract: &[u32],
    overwrite: bool,
) -> Result<PathBuf> {
    pdf_reorder_pages(input, output, pages_to_extract, overwrite)
}

/// Splits a multi-page PDF structurally into individual 1-page PDF files inside `output_dir`,
/// preserving all selectable text, fonts, and vector graphics (zero rasterization).
/// When `selected_pages` is `Some`, only those 1-based pages are written.
pub fn pdf_split_pages(
    input: &Path,
    output_dir: &Path,
    selected_pages: Option<&[u32]>,
    overwrite: bool,
) -> Result<Vec<PathBuf>> {
    let doc = load_lopdf(input)?;
    let all_pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    if all_pages.is_empty() {
        return Err(ShiftDeckError::Pdf("Il PDF non contiene pagine".into()));
    }

    let page_nums: Vec<u32> = match selected_pages {
        Some(list) if !list.is_empty() => {
            for &p in list {
                if !all_pages.contains(&p) {
                    return Err(ShiftDeckError::InvalidArgument(format!(
                        "Pagina {p} fuori intervallo (1..={})",
                        all_pages.len()
                    )));
                }
            }
            list.to_vec()
        }
        _ => all_pages,
    };

    if !output_dir.exists() {
        std::fs::create_dir_all(output_dir).map_err(|source| ShiftDeckError::Io {
            path: output_dir.to_path_buf(),
            source,
        })?;
    }

    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".to_string());

    let pad_width = page_nums.iter().copied().max().unwrap_or(1).to_string().len().max(2);
    let mut outputs = Vec::with_capacity(page_nums.len());

    for page_num in page_nums {
        let out_file = output_dir.join(format!("{stem}_pag_{page_num:0pad_width$}.pdf"));
        let written = pdf_reorder_pages(input, &out_file, &[page_num], overwrite)?;
        outputs.push(written);
    }

    Ok(outputs)
}

/// Inserts a blank page structurally into a PDF right after `after_page` (1-based; 0 inserts at start).
/// Inherits MediaBox dimensions from the reference page (or defaults to A4 595x842 pt).
pub fn pdf_insert_blank_page(
    input: &Path,
    output: &Path,
    after_page: u32,
    overwrite: bool,
) -> Result<PathBuf> {
    let mut doc = load_lopdf(input)?;
    let page_map = doc.get_pages();
    let existing_ids: Vec<ObjectId> = page_map.values().copied().collect();
    if existing_ids.is_empty() {
        return Err(ShiftDeckError::Pdf("Il PDF non contiene pagine".into()));
    }

    let insert_idx = (after_page as usize).min(existing_ids.len());
    let ref_page_id = existing_ids[insert_idx.saturating_sub(1).min(existing_ids.len() - 1)];

    let media_box = inherited_attribute(&doc, ref_page_id, b"MediaBox")
        .unwrap_or_else(|| {
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(595),
                Object::Integer(842),
            ])
        });

    let pages_root_id = find_pages_root(&doc)?;
    let empty_content_id = doc.add_object(Object::Stream(Stream::new(dictionary! {}, Vec::new())));
    let blank_page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => Object::Reference(pages_root_id),
        "MediaBox" => media_box,
        "Resources" => dictionary! {},
        "Contents" => Object::Reference(empty_content_id),
    });

    let mut page_ids = existing_ids;
    page_ids.insert(insert_idx, blank_page_id);
    set_page_tree(&mut doc, &page_ids)?;

    save_lopdf_atomic(&mut doc, output, overwrite)
}

/// Parses a human page range specification such as `"1, 3-5, 7"` into ordered 1-based page numbers.
/// Caps the expanded selection at 10,000 entries to avoid excessive memory allocation on malformed input.
pub fn parse_page_selection(spec: &str, max_page: u32) -> Result<Vec<u32>> {
    const MAX_SELECTED_PAGES: usize = 10_000;
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Ok((1..=max_page.min(MAX_SELECTED_PAGES as u32)).collect());
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some((a_str, b_str)) = token.split_once('-') {
            let a: u32 = a_str
                .trim()
                .parse()
                .map_err(|_| ShiftDeckError::InvalidArgument(format!("Intervallo non valido: '{token}'")))?;
            let b: u32 = b_str
                .trim()
                .parse()
                .map_err(|_| ShiftDeckError::InvalidArgument(format!("Intervallo non valido: '{token}'")))?;
            if a == 0 || b == 0 || a > max_page || b > max_page {
                return Err(ShiftDeckError::InvalidArgument(format!(
                    "Pagine fuori intervallo (1..={max_page}): '{token}'"
                )));
            }
            if a <= b {
                for p in a..=b {
                    if out.len() >= MAX_SELECTED_PAGES {
                        return Err(ShiftDeckError::InvalidArgument(
                            "Troppe pagine selezionate in un solo comando".into(),
                        ));
                    }
                    out.push(p);
                }
            } else {
                for p in (b..=a).rev() {
                    if out.len() >= MAX_SELECTED_PAGES {
                        return Err(ShiftDeckError::InvalidArgument(
                            "Troppe pagine selezionate in un solo comando".into(),
                        ));
                    }
                    out.push(p);
                }
            }
        } else {
            let p: u32 = token
                .parse()
                .map_err(|_| ShiftDeckError::InvalidArgument(format!("Numero pagina non valido: '{token}'")))?;
            if p == 0 || p > max_page {
                return Err(ShiftDeckError::InvalidArgument(format!(
                    "Pagina {p} fuori intervallo (1..={max_page})"
                )));
            }
            if out.len() >= MAX_SELECTED_PAGES {
                return Err(ShiftDeckError::InvalidArgument(
                    "Troppe pagine selezionate in un solo comando".into(),
                ));
            }
            out.push(p);
        }
    }
    if out.is_empty() {
        return Err(ShiftDeckError::InvalidArgument(
            "Seleziona almeno una pagina valida".into(),
        ));
    }
    Ok(out)
}

/// Structurally merges multiple PDFs into a single PDF while preserving selectable text,
/// fonts, and vector graphics (zero rasterization).
pub fn pdf_merge(inputs: &[PathBuf], output: &Path, overwrite: bool) -> Result<PathBuf> {
    if inputs.is_empty() {
        return Err(ShiftDeckError::InvalidArgument(
            "Specificare almeno un file PDF da unire".into(),
        ));
    }

    let mut max_id = 1u32;
    let mut documents_pages: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut documents_objects: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut document = Document::with_version("1.7");

    for path in inputs {
        let mut src = load_lopdf(path)?;
        src.renumber_objects_with(max_id);
        max_id = src.max_id + 1;

        let page_ids: Vec<ObjectId> = src.get_pages().into_values().collect();
        for page_id in page_ids {
            if let Ok(obj) = src.get_object(page_id) {
                documents_pages.insert(page_id, obj.clone());
            }
        }
        documents_objects.extend(src.objects);
    }

    let mut catalog_object: Option<(ObjectId, Object)> = None;
    let mut pages_object: Option<(ObjectId, Object)> = None;

    for (object_id, object) in documents_objects {
        match object.type_name().unwrap_or(b"") {
            b"Catalog" => {
                if catalog_object.is_none() {
                    catalog_object = Some((object_id, object));
                }
            }
            b"Pages" => {
                if let Ok(dict) = object.as_dict() {
                    let mut dict = dict.clone();
                    if let Some((_, ref existing)) = pages_object {
                        if let Ok(existing_dict) = existing.as_dict() {
                            dict.extend(existing_dict);
                        }
                    }
                    pages_object = Some((
                        pages_object.map(|(id, _)| id).unwrap_or(object_id),
                        Object::Dictionary(dict),
                    ));
                }
            }
            b"Page" | b"Outlines" | b"Outline" => {}
            _ => {
                document.objects.insert(object_id, object);
            }
        }
    }

    let (pages_id, pages_obj) = pages_object
        .ok_or_else(|| ShiftDeckError::Pdf("Root /Pages mancante nei PDF sorgenti".into()))?;
    let (catalog_id, catalog_obj) = catalog_object
        .ok_or_else(|| ShiftDeckError::Pdf("Root /Catalog mancante nei PDF sorgenti".into()))?;

    let mut kids: Vec<Object> = Vec::with_capacity(documents_pages.len());
    for (page_id, page_obj) in documents_pages {
        if let Ok(mut page_dict) = page_obj.as_dict().cloned() {
            page_dict.set("Parent", Object::Reference(pages_id));
            document
                .objects
                .insert(page_id, Object::Dictionary(page_dict));
            kids.push(Object::Reference(page_id));
        }
    }

    let mut pages_dict = pages_obj
        .as_dict()
        .map_err(|_| ShiftDeckError::Pdf("Dizionario /Pages non valido".into()))?
        .clone();
    pages_dict.set("Count", Object::Integer(kids.len() as i64));
    pages_dict.set("Kids", Object::Array(kids));
    document
        .objects
        .insert(pages_id, Object::Dictionary(pages_dict));

    let mut catalog_dict = catalog_obj
        .as_dict()
        .map_err(|_| ShiftDeckError::Pdf("Dizionario /Catalog non valido".into()))?
        .clone();
    catalog_dict.set("Pages", Object::Reference(pages_id));
    catalog_dict.remove(b"Outlines");
    document
        .objects
        .insert(catalog_id, Object::Dictionary(catalog_dict));

    document.trailer.set("Root", Object::Reference(catalog_id));
    document.max_id = document.objects.len() as u32;
    document.renumber_objects();
    document.adjust_zero_pages();

    save_lopdf_atomic(&mut document, output, overwrite)
}

/// Converts one or more EXIF-normalized images into a single PDF or separate PDFs.
pub fn images_to_pdf(
    inputs: &[PathBuf],
    output: &Path,
    mode: ImagesToPdfMode,
    jpeg_quality: u8,
    overwrite: bool,
) -> Result<Vec<PathBuf>> {
    if inputs.is_empty() {
        return Err(ShiftDeckError::InvalidArgument(
            "Specificare almeno un'immagine da convertire in PDF".into(),
        ));
    }

    match mode {
        ImagesToPdfMode::SinglePdf => {
            let path = build_pdf_from_images(inputs, output, jpeg_quality, overwrite)?;
            Ok(vec![path])
        }
        ImagesToPdfMode::SeparatePdfs => {
            if !output.exists() {
                std::fs::create_dir_all(output).map_err(|source| ShiftDeckError::Io {
                    path: output.to_path_buf(),
                    source,
                })?;
            }
            let mut results = Vec::with_capacity(inputs.len());
            for img_path in inputs {
                let stem = img_path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "image".to_string());
                let dest = output.join(format!("{stem}.pdf"));
                let written =
                    build_pdf_from_images(std::slice::from_ref(img_path), &dest, jpeg_quality, overwrite)?;
                results.push(written);
            }
            Ok(results)
        }
    }
}

/// Creates a PDF with one image on each page.
fn build_pdf_from_images(
    inputs: &[PathBuf],
    output: &Path,
    jpeg_quality: u8,
    overwrite: bool,
) -> Result<PathBuf> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut page_refs: Vec<Object> = Vec::with_capacity(inputs.len());

    let quality = jpeg_quality.clamp(1, 100);

    for img_path in inputs {
        let img = load_image_exif_normalized(img_path)?;
        let width_px = img.width();
        let height_px = img.height();

        // Composite alpha onto crisp white background for PDF page printing/viewing.
        let rgb = flatten_to_white_rgb(&img);
        let mut jpeg_buf = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_buf, quality);
        enc.encode_image(&rgb)
            .map_err(|e| ShiftDeckError::Image(format!("Codifica immagine per PDF fallita: {e}")))?;

        // Convert pixels to points assuming 96 DPI (clamped nicely so images look natural in readers).
        let page_w_pt = (width_px as f32 * 72.0 / 96.0).max(36.0);
        let page_h_pt = (height_px as f32 * 72.0 / 96.0).max(36.0);

        let image_stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => width_px as i64,
                "Height" => height_px as i64,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
                "Length" => jpeg_buf.len() as i64,
            },
            jpeg_buf,
        );
        let image_id = doc.add_object(Object::Stream(image_stream));

        let content_ops = format!(
            "q\n{page_w_pt:.2} 0 0 {page_h_pt:.2} 0 0 cm\n/Im0 Do\nQ\n"
        );
        let content_stream = Stream::new(dictionary! {}, content_ops.into_bytes());
        let content_id = doc.add_object(Object::Stream(content_stream));

        let resources = dictionary! {
            "XObject" => dictionary! {
                "Im0" => Object::Reference(image_id),
            }
        };

        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => Object::Reference(pages_id),
            "MediaBox" => vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(page_w_pt),
                Object::Real(page_h_pt),
            ],
            "Resources" => resources,
            "Contents" => Object::Reference(content_id),
        });
        page_refs.push(Object::Reference(page_id));
    }

    let pages_dict = dictionary! {
        "Type" => "Pages",
        "Kids" => page_refs.clone(),
        "Count" => page_refs.len() as i64,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => Object::Reference(pages_id),
    });
    doc.trailer.set("Root", Object::Reference(catalog_id));

    save_lopdf_atomic(&mut doc, output, overwrite)
}

/// Replaces transparency with white.
fn flatten_to_white_rgb(img: &image::DynamicImage) -> image::RgbImage {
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

/// Page attributes that a page may inherit from its ancestors in the page tree.
const INHERITABLE_ATTRIBUTES: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
const MAX_PAGE_TREE_DEPTH: usize = 64;

/// Looks up a page attribute on the page itself or on its closest ancestor.
pub(super) fn inherited_attribute(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = page_id;
    for _ in 0..MAX_PAGE_TREE_DEPTH {
        let dict = doc.get_dictionary(current).ok()?;
        if let Ok(value) = dict.get(key) {
            return Some(value.clone());
        }
        current = dict.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// Clockwise page rotation normalized to 0, 90, 180 or 270.
pub(super) fn inherited_rotation(doc: &Document, page_id: ObjectId) -> i32 {
    inherited_attribute(doc, page_id, b"Rotate")
        .and_then(|value| match value {
            Object::Reference(id) => doc.get_object(id).ok()?.as_i64().ok(),
            other => other.as_i64().ok(),
        })
        .map(|degrees| (degrees.rem_euclid(360) / 90 * 90) as i32)
        .unwrap_or(0)
}

/// Copies inherited attributes onto the page, so it no longer depends on its ancestors.
pub(super) fn inherit_page_attributes(doc: &mut Document, page_id: ObjectId) {
    for key in INHERITABLE_ATTRIBUTES {
        if let Some(value) = inherited_attribute(doc, page_id, key) {
            if let Ok(dict) = doc.get_dictionary_mut(page_id) {
                dict.set(key, value);
            }
        }
    }
}

/// Replaces the page tree with a flat list. Intermediate nodes are dropped, therefore
/// everything the pages inherited from them is copied onto the pages first.
pub(super) fn set_page_tree(doc: &mut Document, page_ids: &[ObjectId]) -> Result<()> {
    let root_id = find_pages_root(doc)?;
    for &page_id in page_ids {
        inherit_page_attributes(doc, page_id);
    }
    for &page_id in page_ids {
        if let Ok(dict) = doc.get_dictionary_mut(page_id) {
            dict.set("Parent", Object::Reference(root_id));
        }
    }
    let root = doc
        .get_dictionary_mut(root_id)
        .map_err(|e| ShiftDeckError::Pdf(format!("Nodo /Pages non valido: {e}")))?;
    root.set("Count", Object::Integer(page_ids.len() as i64));
    root.set(
        "Kids",
        Object::Array(page_ids.iter().copied().map(Object::Reference).collect()),
    );
    Ok(())
}

/// Finds the root of the page tree.
fn find_pages_root(doc: &Document) -> Result<ObjectId> {
    let catalog_id = doc
        .trailer
        .get(b"Root")
        .and_then(|o| o.as_reference())
        .map_err(|_| ShiftDeckError::Pdf("Catalogo PDF non trovato".into()))?;
    let catalog = doc
        .get_dictionary(catalog_id)
        .map_err(|_| ShiftDeckError::Pdf("Dizionario /Catalog non valido".into()))?;
    catalog
        .get(b"Pages")
        .and_then(|o| o.as_reference())
        .map_err(|_| ShiftDeckError::Pdf("Nodo /Pages non trovato".into()))
}

/// Utility used in unit tests and fixtures to synthesize a clean multi-page text PDF locally.
pub fn create_sample_text_pdf(output: &Path, page_texts: &[&str], overwrite: bool) -> Result<PathBuf> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });

    let mut page_refs = Vec::with_capacity(page_texts.len());
    for text in page_texts {
        let escaped = text
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        let stream_data = format!(
            "BT\n/F1 18 Tf\n72 720 Td\n({escaped}) Tj\nET\n"
        );
        let content_id = doc.add_object(Object::Stream(Stream::new(
            dictionary! {},
            stream_data.into_bytes(),
        )));

        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => Object::Reference(pages_id),
            "MediaBox" => vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(595),
                Object::Integer(842),
            ],
            "Resources" => dictionary! {
                "Font" => dictionary! {
                    "F1" => Object::Reference(font_id),
                },
            },
            "Contents" => Object::Reference(content_id),
        });
        page_refs.push(Object::Reference(page_id));
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => page_refs.clone(),
            "Count" => page_refs.len() as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => Object::Reference(pages_id),
    });
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut buf = Cursor::new(Vec::new());
    doc.save_to(&mut buf)
        .map_err(|e| ShiftDeckError::Pdf(format!("Creazione PDF di esempio fallita: {e}")))?;
    let target = non_destructive_path(output, overwrite);
    write_bytes_atomic(&target, buf.get_ref(), overwrite)
}
