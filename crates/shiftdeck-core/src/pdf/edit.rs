//! Applies every pending viewer edit (page order, rotation, blank pages, annotations) in one pass.
//!
//! The viewer keeps edits in memory and calls [`pdf_apply_edits`] only when the user saves, so the
//! original file is read once and atomically replaced once.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};

use super::annotations::{apply_annotations, PdfAnnotationSet};
use super::structure::{
    inherit_page_attributes, inherited_rotation, load_lopdf, save_lopdf_atomic, set_page_tree,
};
use crate::error::{Result, ShiftDeckError};

/// One page of the resulting document, in final order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PagePlan {
    /// 1-based page of the input file, or `None` for a new blank page.
    pub source: Option<u32>,
    /// Clockwise rotation added to the page's own rotation.
    pub rotate: i32,
    /// Size of a blank page; ignored for existing pages.
    pub width_pt: f32,
    pub height_pt: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfEdits {
    pub pages: Vec<PagePlan>,
    /// Annotation page numbers refer to the final order.
    #[serde(flatten)]
    pub annotations: PdfAnnotationSet,
}

/// Applies every change to `input` and writes the result once.
pub fn pdf_apply_edits(
    input: &Path,
    output: &Path,
    edits: &PdfEdits,
    overwrite: bool,
) -> Result<PathBuf> {
    save_lopdf_atomic(&mut edited_document(input, edits)?, output, overwrite)
}

/// The edited PDF in memory, used to print without saving.
pub fn pdf_edited_bytes(input: &Path, edits: &PdfEdits) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    edited_document(input, edits)?
        .save_to(&mut bytes)
        .map_err(|e| ShiftDeckError::Pdf(format!("Preparazione del PDF fallita: {e}")))?;
    Ok(bytes)
}

/// Builds the edited document in memory.
fn edited_document(input: &Path, edits: &PdfEdits) -> Result<Document> {
    if edits.pages.is_empty() {
        return Err(ShiftDeckError::InvalidArgument(
            "Un PDF deve contenere almeno una pagina".into(),
        ));
    }

    let mut doc = load_lopdf(input)?;
    let originals = doc.get_pages();
    let mut used = HashSet::new();
    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(edits.pages.len());

    for plan in &edits.pages {
        if plan.rotate % 90 != 0 {
            return Err(ShiftDeckError::InvalidArgument(
                "La rotazione deve essere un multiplo di 90 gradi".into(),
            ));
        }
        let page_id = match plan.source {
            Some(number) => {
                let id = *originals.get(&number).ok_or_else(|| {
                    ShiftDeckError::InvalidArgument(format!("Pagina {number} non presente nel PDF"))
                })?;
                if !used.insert(number) {
                    return Err(ShiftDeckError::InvalidArgument(format!(
                        "Pagina {number} indicata due volte"
                    )));
                }
                id
            }
            None => add_blank_page(&mut doc, plan.width_pt, plan.height_pt),
        };
        if plan.rotate % 360 != 0 {
            let next = (inherited_rotation(&doc, page_id) + plan.rotate).rem_euclid(360);
            doc.get_dictionary_mut(page_id)
                .map_err(|e| ShiftDeckError::Pdf(format!("Pagina non valida: {e}")))?
                .set("Rotate", Object::Integer(next as i64));
        }
        page_ids.push(page_id);
    }

    // Leave the original page tree untouched when only rotations or annotations changed.
    let same_order = page_ids.iter().eq(originals.values());
    if !same_order {
        set_page_tree(&mut doc, &page_ids)?;
        doc.prune_objects();
    }

    if !edits.annotations.annotations.is_empty() {
        for &page_id in &page_ids {
            inherit_page_attributes(&mut doc, page_id);
        }
        apply_annotations(&mut doc, &edits.annotations)?;
    }

    Ok(doc)
}

/// Creates an empty page of the given size.
fn add_blank_page(doc: &mut Document, width_pt: f32, height_pt: f32) -> ObjectId {
    let side = |value: f32, fallback: f32| {
        if value.is_finite() && value > 0.0 {
            value.clamp(3.0, 14_400.0)
        } else {
            fallback
        }
    };
    let content_id = doc.add_object(Object::Stream(Stream::new(dictionary! {}, Vec::new())));
    doc.add_object(dictionary! {
        "Type" => "Page",
        "MediaBox" => vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Real(side(width_pt, 595.0)),
            Object::Real(side(height_pt, 842.0)),
        ],
        "Rotate" => Object::Integer(0),
        "Resources" => dictionary! {},
        "Contents" => Object::Reference(content_id),
    })
}
