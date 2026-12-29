//! Native PDF vector annotation serializer (`lopdf`).
//!
//! Writes standards-compliant `/Annots` dictionaries with explicit `/AP` appearance streams
//! (or optional flattened vector content streams) so annotations remain sharp and render
//! identically in Adobe Reader, Edge, Chrome, and PDFium without rasterizing the document.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use serde::{Deserialize, Serialize};

use super::picture::embed_picture;
use super::structure::{inherited_attribute, inherited_rotation, load_lopdf, save_lopdf_atomic};
use crate::error::{Result, ShiftDeckError};

const MAX_ANNOTATIONS_PER_SAVE: usize = 10_000;
const MAX_POINTS_PER_ANNOTATION: usize = 50_000;
const MIN_FONT_PT: f32 = 6.0;
const MAX_FONT_PT: f32 = 200.0;
/// Distinct from the names used by real documents, whose fonts must not be replaced.
const FONT_NAME: &str = "SDHelv";

/// Normalized point on a PDF page where `(0.0, 0.0)` is top-left and `(1.0, 1.0)` is bottom-right.
/// Using normalized coordinates ensures perfect fidelity across zoom levels and DPI changes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct AnnotationPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Highlight,
    Ink,
    Rect,
    Arrow,
    Text,
    Signature,
    Image,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageAnnotation {
    pub id: String,
    /// 1-based page number.
    pub page_number: u32,
    pub kind: AnnotationKind,
    /// Hex color like `#F5C518` or `#141414`.
    pub color: String,
    /// Opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// Stroke width in normalized page-width units (e.g. `0.004`).
    pub stroke_width: f32,
    /// Path points (used by Ink/Signature, or `[start, end]` for the others).
    pub points: Vec<AnnotationPoint>,
    /// Optional text content for `Text` annotations.
    pub text: Option<String>,
    /// Optional font size in PDF points for `Text` annotations.
    pub font_size_pt: Option<f32>,
    /// Clockwise degrees text and pictures appear turned, when their page was rotated afterwards.
    #[serde(default)]
    pub rotation: i32,
    /// Data URL of the picture, for `Image` annotations.
    #[serde(default)]
    pub image: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfAnnotationSet {
    pub annotations: Vec<PageAnnotation>,
    /// When `true`, burns vector strokes directly into the page content stream ("Appiattisci PDF").
    /// When `false` (default), saves native PDF `/Annots` dictionaries with `/AP` appearance streams
    /// so annotations remain vector-editable and render identically in Adobe Reader, Edge, and Chrome.
    #[serde(default)]
    pub flatten: bool,
}

/// Serializes vector annotations into a PDF without rasterizing the document.
/// Preserves selectable text and generates explicit appearance streams (`/AP`)
/// so every standards-compliant PDF viewer displays them identically.
pub fn save_annotations_to_pdf(
    input: &Path,
    output: &Path,
    set: &PdfAnnotationSet,
    overwrite: bool,
) -> Result<PathBuf> {
    let mut doc = load_lopdf(input)?;
    apply_annotations(&mut doc, set)?;
    save_lopdf_atomic(&mut doc, output, overwrite)
}

/// Adds the annotations to an already loaded document. Points are relative to the page as it
/// is displayed, so `/Rotate` and `/CropBox` are taken into account.
pub(super) fn apply_annotations(doc: &mut Document, set: &PdfAnnotationSet) -> Result<()> {
    let pages = doc.get_pages();
    if pages.is_empty() {
        return Err(ShiftDeckError::Pdf("Il PDF non contiene pagine".into()));
    }

    // Shared standard Helvetica font object for FreeText / flattened text annotations.
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });

    // The same picture placed several times is stored once.
    let mut embedded: HashMap<&str, ObjectId> = HashMap::new();

    for annot in set.annotations.iter().take(MAX_ANNOTATIONS_PER_SAVE) {
        let Some(&page_id) = pages.get(&annot.page_number) else {
            continue;
        };
        if annot.points.is_empty() || annot.points.len() > MAX_POINTS_PER_ANNOTATION {
            continue;
        }
        if !annot
            .points
            .iter()
            .all(|p| p.x.is_finite() && p.y.is_finite())
        {
            continue;
        }
        let frame = PageFrame::of(doc, page_id);
        let (r, g, b) = parse_hex_color(&annot.color);
        let opacity = if annot.opacity.is_finite() {
            annot.opacity.clamp(0.05, 1.0)
        } else {
            1.0
        };
        let stroke_w = if annot.stroke_width.is_finite() {
            annot.stroke_width
        } else {
            0.004
        };
        let line_w = (stroke_w * frame.displayed_width()).clamp(0.75, 24.0);

        let picture = match (annot.kind, annot.image.as_deref()) {
            (AnnotationKind::Image, Some(data_url)) => {
                let id = match embedded.get(data_url) {
                    Some(&id) => id,
                    None => embed_picture(doc, data_url)?,
                };
                embedded.insert(data_url, id);
                Some(id)
            }
            (AnnotationKind::Image, None) => continue,
            _ => None,
        };
        let shared = SharedResources { font_id, picture };

        if set.flatten {
            let ops = build_vector_stream_ops(annot, &frame, &shared, (r, g, b), line_w);
            if ops.is_empty() {
                continue;
            }
            append_flattened_stream(doc, page_id, &shared, opacity, &ops)?;
        } else if let Some(annot_id) =
            create_native_annotation(doc, &shared, annot, &frame, (r, g, b), opacity, line_w)
        {
            attach_annotation_to_page(doc, page_id, annot_id)?;
        }
    }
    Ok(())
}

/// Objects an annotation may draw with.
struct SharedResources {
    font_id: ObjectId,
    picture: Option<ObjectId>,
}

/// Resource name of a picture, unique within the document.
fn picture_name(id: ObjectId) -> String {
    format!("SDIm{}", id.0)
}

/// Visible page area in PDF units together with the clockwise rotation used to display it.
struct PageFrame {
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    rotation: i32,
}

impl PageFrame {
    /// Reads the geometry of a page.
    fn of(doc: &Document, page_id: ObjectId) -> Self {
        let media = page_box(doc, page_id, b"MediaBox").unwrap_or((0.0, 0.0, 595.0, 842.0));
        let (x0, y0, x1, y1) = page_box(doc, page_id, b"CropBox")
            .map(|crop| {
                (
                    crop.0.max(media.0),
                    crop.1.max(media.1),
                    crop.2.min(media.2),
                    crop.3.min(media.3),
                )
            })
            .filter(|b| b.2 > b.0 && b.3 > b.1)
            .unwrap_or(media);
        Self {
            x0,
            y0,
            w: (x1 - x0).max(1.0),
            h: (y1 - y0).max(1.0),
            rotation: inherited_rotation(doc, page_id),
        }
    }

    /// Page width as seen, after its rotation.
    fn displayed_width(&self) -> f32 {
        if self.rotation % 180 == 0 {
            self.w
        } else {
            self.h
        }
    }

    /// Converts a displayed point (origin top-left, 0..1) to PDF user space.
    fn to_pdf(&self, p: AnnotationPoint) -> (f32, f32) {
        let (x, y) = (p.x.clamp(0.0, 1.0), p.y.clamp(0.0, 1.0));
        let (u, v) = match self.rotation {
            90 => (y, 1.0 - x),
            180 => (1.0 - x, 1.0 - y),
            270 => (1.0 - y, x),
            _ => (x, y),
        };
        (self.x0 + u * self.w, self.y0 + (1.0 - v) * self.h)
    }

    /// Direction, in PDF user space, that is displayed as left-to-right.
    /// `turned` is the clockwise rotation of the text itself.
    fn text_direction(&self, turned: i32) -> (f32, f32) {
        match (self.rotation - turned % 360).rem_euclid(360) {
            90 => (0.0, 1.0),
            180 => (-1.0, 0.0),
            270 => (0.0, -1.0),
            _ => (1.0, 0.0),
        }
    }
}

/// Reads a possibly inherited or indirect page box as `(x0, y0, x1, y1)`.
fn page_box(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<(f32, f32, f32, f32)> {
    let value = inherited_attribute(doc, page_id, key)?;
    let array = resolve(doc, &value).as_array().ok()?;
    if array.len() != 4 {
        return None;
    }
    let v: Vec<f32> = array.iter().map(|o| obj_to_f32(resolve(doc, o))).collect();
    Some((v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])))
}

/// Follows an indirect reference, returning the object itself when it is already direct.
fn resolve<'a>(doc: &'a Document, object: &'a Object) -> &'a Object {
    match object {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(object),
        _ => object,
    }
}

/// Reads a PDF number, integer or real.
fn obj_to_f32(obj: &Object) -> f32 {
    match obj {
        Object::Real(v) => *v,
        Object::Integer(v) => *v as f32,
        _ => 0.0,
    }
}

/// Smallest box around the points, enlarged by `pad`.
fn bbox_of_points(pts: &[(f32, f32)], pad: f32) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(x, y) in pts {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    (min_x - pad, min_y - pad, max_x + pad, max_y + pad)
}

/// Creates a standard PDF annotation that other programs can read.
fn create_native_annotation(
    doc: &mut Document,
    shared: &SharedResources,
    annot: &PageAnnotation,
    frame: &PageFrame,
    rgb: (f32, f32, f32),
    opacity: f32,
    line_w: f32,
) -> Option<ObjectId> {
    if annot.points.is_empty() {
        return None;
    }

    let pdf_pts: Vec<(f32, f32)> = annot
        .points
        .iter()
        .map(|&p| frame.to_pdf(p))
        .collect();

    let pad = (line_w * 3.0).max(10.0);
    let (mut rx0, mut ry0, mut rx1, mut ry1) = bbox_of_points(&pdf_pts, pad);

    if annot.kind == AnnotationKind::Text {
        let font_sz = annot.font_size_pt.unwrap_or(14.0).clamp(MIN_FONT_PT, MAX_FONT_PT);
        let text_len = annot.text.as_deref().unwrap_or("").chars().count().max(6) as f32;
        let (tx, ty) = pdf_pts[0];
        let (dx, dy) = frame.text_direction(annot.rotation);
        let corner = |along: f32, up: f32| (tx + along * dx - up * dy, ty + along * dy + up * dx);
        let text_box = [
            corner(-4.0, -font_sz * 1.4),
            corner(text_len * font_sz * 0.62 + 16.0, font_sz),
        ];
        let (bx0, by0, bx1, by1) = bbox_of_points(&text_box, 0.0);
        rx0 = rx0.min(bx0);
        ry0 = ry0.min(by0);
        rx1 = rx1.max(bx1);
        ry1 = ry1.max(by1);
    }

    let ops = build_vector_stream_ops(annot, frame, shared, rgb, line_w);
    if ops.is_empty() {
        return None;
    }

    let gs_id = doc.add_object(dictionary! {
        "Type" => "ExtGState",
        "ca" => Object::Real(opacity),
        "CA" => Object::Real(opacity),
        "BM" => if annot.kind == AnnotationKind::Highlight {
            Object::Name(b"Multiply".to_vec())
        } else {
            Object::Name(b"Normal".to_vec())
        },
    });

    let ap_stream_body = format!("q\n/GS0 gs\n{ops}\nQ\n");
    let mut resources = dictionary! {
        "ExtGState" => dictionary! { "GS0" => Object::Reference(gs_id) },
        "Font" => dictionary! { FONT_NAME => Object::Reference(shared.font_id) },
    };
    if let Some(id) = shared.picture {
        resources.set("XObject", dictionary! { picture_name(id) => Object::Reference(id) });
    }
    let ap_form = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "FormType" => 1,
            "BBox" => vec![
                Object::Real(rx0),
                Object::Real(ry0),
                Object::Real(rx1),
                Object::Real(ry1),
            ],
            "Resources" => resources,
        },
        ap_stream_body.into_bytes(),
    );
    let ap_id = doc.add_object(Object::Stream(ap_form));

    let subtype = match annot.kind {
        AnnotationKind::Highlight => "Highlight",
        AnnotationKind::Ink | AnnotationKind::Signature => "Ink",
        AnnotationKind::Rect => "Square",
        AnnotationKind::Arrow => "Line",
        AnnotationKind::Text => "FreeText",
        AnnotationKind::Image => "Stamp",
    };

    let mut dict = dictionary! {
        "Type" => "Annot",
        "Subtype" => subtype,
        "Rect" => vec![
            Object::Real(rx0),
            Object::Real(ry0),
            Object::Real(rx1),
            Object::Real(ry1),
        ],
        "C" => vec![
            Object::Real(rgb.0),
            Object::Real(rgb.1),
            Object::Real(rgb.2),
        ],
        "CA" => Object::Real(opacity),
        "F" => Object::Integer(4), // Print flag
        "AP" => dictionary! {
            "N" => Object::Reference(ap_id),
        },
    };

    match annot.kind {
        AnnotationKind::Highlight => {
            if pdf_pts.len() >= 2 {
                let (x1, y1) = pdf_pts[0];
                let (x2, y2) = pdf_pts[1];
                let lx = x1.min(x2);
                let rx = x1.max(x2);
                let by = y1.min(y2);
                let ty = y1.max(y2);
                dict.set(
                    "QuadPoints",
                    Object::Array(vec![
                        Object::Real(lx),
                        Object::Real(ty),
                        Object::Real(rx),
                        Object::Real(ty),
                        Object::Real(lx),
                        Object::Real(by),
                        Object::Real(rx),
                        Object::Real(by),
                    ]),
                );
            }
        }
        AnnotationKind::Ink | AnnotationKind::Signature => {
            let mut coords = Vec::with_capacity(pdf_pts.len() * 2);
            for &(x, y) in &pdf_pts {
                coords.push(Object::Real(x));
                coords.push(Object::Real(y));
            }
            dict.set("InkList", Object::Array(vec![Object::Array(coords)]));
            dict.set("BS", dictionary! { "W" => Object::Real(line_w) });
        }
        AnnotationKind::Image => {}
        AnnotationKind::Rect => {
            dict.set("BS", dictionary! { "W" => Object::Real(line_w) });
        }
        AnnotationKind::Arrow => {
            if pdf_pts.len() >= 2 {
                let (x1, y1) = pdf_pts[0];
                let (x2, y2) = pdf_pts[1];
                dict.set(
                    "L",
                    Object::Array(vec![
                        Object::Real(x1),
                        Object::Real(y1),
                        Object::Real(x2),
                        Object::Real(y2),
                    ]),
                );
                dict.set(
                    "LE",
                    Object::Array(vec![
                        Object::Name(b"None".to_vec()),
                        Object::Name(b"ClosedArrow".to_vec()),
                    ]),
                );
                dict.set("BS", dictionary! { "W" => Object::Real(line_w) });
            }
        }
        AnnotationKind::Text => {
            let content = annot.text.as_deref().unwrap_or("");
            dict.set(
                "Contents",
                Object::String(content.as_bytes().to_vec(), StringFormat::Literal),
            );
            let font_sz = annot.font_size_pt.unwrap_or(14.0).clamp(MIN_FONT_PT, MAX_FONT_PT);
            let da = format!("/{FONT_NAME} {font_sz:.1} Tf {:.3} {:.3} {:.3} rg", rgb.0, rgb.1, rgb.2);
            dict.set("DA", Object::String(da.into_bytes(), StringFormat::Literal));
        }
    }

    Some(doc.add_object(Object::Dictionary(dict)))
}

/// Drawing instructions of an annotation, in the PDF language.
fn build_vector_stream_ops(
    annot: &PageAnnotation,
    frame: &PageFrame,
    shared: &SharedResources,
    rgb: (f32, f32, f32),
    line_w: f32,
) -> String {
    let pts: Vec<(f32, f32)> = annot
        .points
        .iter()
        .map(|&p| frame.to_pdf(p))
        .collect();
    if pts.is_empty() {
        return String::new();
    }

    let (r, g, b) = rgb;

    match annot.kind {
        AnnotationKind::Highlight => {
            if pts.len() < 2 {
                return String::new();
            }
            let (x1, y1) = pts[0];
            let (x2, y2) = pts[1];
            let lx = x1.min(x2);
            let by = y1.min(y2);
            let w = (x2 - x1).abs().max(2.0);
            let h = (y2 - y1).abs().max(4.0);
            format!("{r:.3} {g:.3} {b:.3} rg\n{lx:.2} {by:.2} {w:.2} {h:.2} re f\n")
        }
        AnnotationKind::Rect => {
            if pts.len() < 2 {
                return String::new();
            }
            let (x1, y1) = pts[0];
            let (x2, y2) = pts[1];
            let lx = x1.min(x2);
            let by = y1.min(y2);
            let w = (x2 - x1).abs().max(1.0);
            let h = (y2 - y1).abs().max(1.0);
            format!(
                "{r:.3} {g:.3} {b:.3} RG\n{line_w:.2} w\n1 J 1 j\n{lx:.2} {by:.2} {w:.2} {h:.2} re S\n"
            )
        }
        AnnotationKind::Image => {
            let (Some(id), true) = (shared.picture, pts.len() >= 2) else {
                return String::new();
            };
            let (left, bottom, right, top) = bbox_of_points(&pts[..2], 0.0);
            let (w, h) = (right - left, top - bottom);
            // Maps the picture's right and up directions onto the page.
            let (dx, dy) = frame.text_direction(annot.rotation);
            let (along, up) = if dx != 0.0 { (w, h) } else { (h, w) };
            let x = if dx - dy > 0.0 { left } else { right };
            let y = if dx + dy > 0.0 { bottom } else { top };
            format!(
                "{:.3} {:.3} {:.3} {:.3} {x:.3} {y:.3} cm\n/{} Do\n",
                dx * along,
                dy * along,
                -dy * up,
                dx * up,
                picture_name(id)
            )
        }
        AnnotationKind::Ink | AnnotationKind::Signature => {
            if pts.len() == 1 {
                let (x, y) = pts[0];
                return format!(
                    "{r:.3} {g:.3} {b:.3} RG\n{line_w:.2} w\n1 J 1 j\n{x:.2} {y:.2} m {x:.2} {y:.2} l S\n"
                );
            }
            let mut s = format!("{r:.3} {g:.3} {b:.3} RG\n{line_w:.2} w\n1 J 1 j\n");
            s.push_str(&format!("{:.2} {:.2} m\n", pts[0].0, pts[0].1));
            for &(x, y) in &pts[1..] {
                s.push_str(&format!("{x:.2} {y:.2} l\n"));
            }
            s.push_str("S\n");
            s
        }
        AnnotationKind::Arrow => {
            if pts.len() < 2 {
                return String::new();
            }
            let (x1, y1) = pts[0];
            let (x2, y2) = pts[1];
            let angle = (y2 - y1).atan2(x2 - x1);
            let head_len = (line_w * 4.5).clamp(8.0, 22.0);
            let spread = 0.45_f32;
            let hx1 = x2 - head_len * (angle - spread).cos();
            let hy1 = y2 - head_len * (angle - spread).sin();
            let hx2 = x2 - head_len * (angle + spread).cos();
            let hy2 = y2 - head_len * (angle + spread).sin();
            format!(
                "{r:.3} {g:.3} {b:.3} RG\n{r:.3} {g:.3} {b:.3} rg\n{line_w:.2} w\n1 J 1 j\n\
                 {x1:.2} {y1:.2} m {x2:.2} {y2:.2} l S\n\
                 {x2:.2} {y2:.2} m {hx1:.2} {hy1:.2} l {hx2:.2} {hy2:.2} l h f\n"
            )
        }
        AnnotationKind::Text => {
            let text = annot.text.as_deref().unwrap_or("").trim();
            if text.is_empty() {
                return String::new();
            }
            let (x, y) = pts[0];
            let font_sz = annot.font_size_pt.unwrap_or(14.0).clamp(MIN_FONT_PT, MAX_FONT_PT);
            let (dx, dy) = frame.text_direction(annot.rotation);
            let mut s = format!("BT\n/{FONT_NAME} {font_sz:.1} Tf\n{r:.3} {g:.3} {b:.3} rg\n");
            for (idx, line) in text.lines().enumerate() {
                let drop = (idx as f32) * (font_sz * 1.25);
                let (lx, ly) = (x + drop * dy, y - drop * dx);
                let escaped = escape_pdf_literal(line);
                s.push_str(&format!("{dx} {dy} {} {dx} {lx:.2} {ly:.2} Tm\n({escaped}) Tj\n", -dy));
            }
            s.push_str("ET\n");
            s
        }
    }
}

/// Adds an annotation to the list of its page.
fn attach_annotation_to_page(
    doc: &mut Document,
    page_id: ObjectId,
    annot_id: ObjectId,
) -> Result<()> {
    let existing = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Annots").ok())
        .cloned();

    let mut annots_vec = match existing {
        Some(Object::Array(arr)) => arr,
        Some(Object::Reference(ref_id)) => doc
            .get_object(ref_id)
            .ok()
            .and_then(|o| o.as_array().ok())
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    annots_vec.push(Object::Reference(annot_id));

    let page_dict = doc
        .get_dictionary_mut(page_id)
        .map_err(|e| ShiftDeckError::Pdf(format!("Impossibile aggiornare /Annots: {e}")))?;
    page_dict.set("Annots", Object::Array(annots_vec));
    Ok(())
}

/// Draws directly on the page, making the annotations permanent.
fn append_flattened_stream(
    doc: &mut Document,
    page_id: ObjectId,
    shared: &SharedResources,
    opacity: f32,
    ops: &str,
) -> Result<()> {
    let gs_id = doc.add_object(dictionary! {
        "Type" => "ExtGState",
        "ca" => Object::Real(opacity),
        "CA" => Object::Real(opacity),
    });
    let gs_name = format!("SDGS{}", gs_id.0);
    let stream_text = format!("q\n/{gs_name} gs\n{ops}\nQ\n");
    let content_id = doc.add_object(Object::Stream(Stream::new(
        dictionary! {},
        stream_text.into_bytes(),
    )));

    // Extend the page's own resources: they may be inherited or stored as indirect objects.
    let sub_dict = |parent: &Dictionary, key: &[u8]| {
        parent
            .get(key)
            .ok()
            .and_then(|o| resolve(doc, o).as_dict().ok())
            .cloned()
            .unwrap_or_default()
    };
    let mut res_dict = inherited_attribute(doc, page_id, b"Resources")
        .and_then(|o| resolve(doc, &o).as_dict().ok().cloned())
        .unwrap_or_default();
    let mut font_dict = sub_dict(&res_dict, b"Font");
    let mut gs_dict = sub_dict(&res_dict, b"ExtGState");
    font_dict.set(FONT_NAME, Object::Reference(shared.font_id));
    gs_dict.set(gs_name, Object::Reference(gs_id));
    res_dict.set("Font", Object::Dictionary(font_dict));
    res_dict.set("ExtGState", Object::Dictionary(gs_dict));
    if let Some(id) = shared.picture {
        let mut pictures = sub_dict(&res_dict, b"XObject");
        pictures.set(picture_name(id), Object::Reference(id));
        res_dict.set("XObject", Object::Dictionary(pictures));
    }

    let mut contents = match doc.get_dictionary(page_id).and_then(|d| d.get(b"Contents")) {
        Ok(existing) => match resolve(doc, existing) {
            Object::Array(streams) => streams.clone(),
            _ => vec![existing.clone()],
        },
        Err(_) => Vec::new(),
    };
    contents.push(Object::Reference(content_id));

    let page_dict = doc
        .get_dictionary_mut(page_id)
        .map_err(|e| ShiftDeckError::Pdf(format!("Impossibile appiattire pagina: {e}")))?;
    page_dict.set("Resources", Object::Dictionary(res_dict));
    page_dict.set("Contents", Object::Array(contents));
    Ok(())
}

/// Protects the characters that have a meaning inside a PDF string.
fn escape_pdf_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if c.is_ascii() => out.push(c),
            // Map common Italian accented characters to WinAnsi / Latin-1 octal escapes.
            c if (c as u32) <= 0xFF => out.push_str(&format!("\\{:03o}", c as u32)),
            _ => out.push('?'),
        }
    }
    out
}

/// "#rrggbb" to the 0..1 values used by PDF.
fn parse_hex_color(hex: &str) -> (f32, f32, f32) {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(20);
        let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(20);
        let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(20);
        return (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    }
    (0.96, 0.77, 0.09)
}
