//! High-fidelity PDF rendering engine backed by bundled `pdfium.dll`.
//!
//! Reads source PDFs fully into memory before binding to PDFium so Diamond ShiftDeck
//! never holds a persistent Windows OS file lock (`ERROR_SHARING_VIOLATION`) on open documents.

use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use image::{DynamicImage, ImageFormat, RgbaImage};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use super::picture::encode_jpeg;
use crate::error::{Result, ShiftDeckError};
use crate::fs_safe::{locate_bundled_binary, non_destructive_path, read_all_release_handle, write_bytes_atomic};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfPageInfo {
    /// 1-based page number.
    pub page_number: u32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub rotation_degrees: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfDocumentInfo {
    pub path: String,
    pub file_size_bytes: u64,
    pub page_count: u32,
    pub title: Option<String>,
    pub author: Option<String>,
    pub pages: Vec<PdfPageInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderedPage {
    pub page_number: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub png_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PdfExportFormat {
    Png,
    Jpg,
    Webp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfExportOptions {
    pub dpi: u32,
    pub format: PdfExportFormat,
    /// Quality 1..=100 for JPG.
    pub quality: u8,
    /// Optional 1-based pages to export; `None` exports all pages.
    pub pages: Option<Vec<u32>>,
    pub overwrite: bool,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            dpi: 150,
            format: PdfExportFormat::Png,
            quality: 90,
            pages: None,
            overwrite: false,
        }
    }
}

/// Loads PDFium from the files shipped with the app, or from the system.
fn bind_pdfium() -> Result<Pdfium> {
    if let Some(dll_path) = locate_bundled_binary("pdfium.dll", Some("SHIFTDECK_PDFIUM_PATH")) {
        let bindings = Pdfium::bind_to_library(&dll_path).map_err(|e| {
            ShiftDeckError::PdfiumUnavailable(format!(
                "Impossibile caricare {}: {e}",
                dll_path.display()
            ))
        })?;
        return Ok(Pdfium::new(bindings));
    }

    let bindings = Pdfium::bind_to_system_library().map_err(|e| {
        ShiftDeckError::PdfiumUnavailable(format!(
            "pdfium.dll non trovata in bin/ né nel sistema ({e})"
        ))
    })?;
    Ok(Pdfium::new(bindings))
}

/// The document currently shown in the viewer, kept parsed between renders.
struct OpenDocument {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
    document: PdfDocument<'static>,
}

/// PDFium state owned by a single dedicated thread. PDFium is not thread-safe, and
/// `pdfium-render` holds a global lock for as long as a `Pdfium` value exists, so every
/// call must go through [`with_engine`].
#[derive(Default)]
struct Engine {
    pdfium: Option<&'static Pdfium>,
    open: Option<OpenDocument>,
    /// Copy being printed, with the unsaved edits already applied.
    printing: Option<PdfDocument<'static>>,
}

impl Engine {
    /// Returns PDFium, loading it the first time.
    fn pdfium(&mut self) -> Result<&'static Pdfium> {
        if let Some(pdfium) = self.pdfium {
            return Ok(pdfium);
        }
        // Lives until the process exits, so the library is initialised only once.
        let pdfium: &'static Pdfium = Box::leak(Box::new(bind_pdfium()?));
        self.pdfium = Some(pdfium);
        Ok(pdfium)
    }

    /// Reads a PDF fully into memory, so the file is never locked.
    fn load(&mut self, path: &Path) -> Result<PdfDocument<'static>> {
        let bytes = read_all_release_handle(path)?;
        self.pdfium()?
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| ShiftDeckError::Pdf(format!("Impossibile aprire il PDF: {e}")))
    }

    /// Returns the parsed document, re-reading it only when the file changed on disk.
    fn document(&mut self, path: &Path) -> Result<&PdfDocument<'static>> {
        let meta = std::fs::metadata(path).map_err(|source| ShiftDeckError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let modified = meta.modified().ok();
        let len = meta.len();
        let fresh = self
            .open
            .as_ref()
            .is_some_and(|o| o.path == path && o.modified == modified && o.len == len);
        if !fresh {
            self.open = None;
            let document = self.load(path)?;
            self.open = Some(OpenDocument {
                path: path.to_path_buf(),
                modified,
                len,
                document,
            });
        }
        self.open
            .as_ref()
            .map(|o| &o.document)
            .ok_or_else(|| ShiftDeckError::Pdf("Documento non disponibile".into()))
    }
}

type Job = Box<dyn FnOnce(&mut Engine) + Send>;

/// Runs `job` on the PDFium thread and waits for its result.
fn with_engine<T, F>(job: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Engine) -> Result<T> + Send + 'static,
{
    static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            let mut engine = Engine::default();
            for job in rx {
                // A malformed PDF must not take the whole engine down with it.
                if catch_unwind(AssertUnwindSafe(|| job(&mut engine))).is_err() {
                    engine.open = None;
                }
            }
        });
        tx
    });

    let stopped = || ShiftDeckError::Pdf("Il motore PDF si è interrotto".into());
    let (tx, rx) = channel();
    jobs.send(Box::new(move |engine| {
        let _ = tx.send(job(engine));
    }))
    .map_err(|_| stopped())?;
    rx.recv().map_err(|_| stopped())?
}

/// Tells whether PDFs can be opened.
pub fn pdfium_available() -> bool {
    with_engine(|engine| engine.pdfium().map(|_| ())).is_ok()
}

/// Inspects a PDF without holding an OS file lock and without replacing the open document.
pub fn pdf_info(path: &Path) -> Result<PdfDocumentInfo> {
    let path = path.to_path_buf();
    with_engine(move |engine| describe_document(&engine.load(&path)?, &path))
}

/// Like [`pdf_info`], but keeps the document parsed so the following renders are immediate.
pub fn pdf_open(path: &Path) -> Result<PdfDocumentInfo> {
    let path = path.to_path_buf();
    with_engine(move |engine| describe_document(engine.document(&path)?, &path))
}

/// Collects pages, sizes and metadata.
fn describe_document(doc: &PdfDocument<'_>, path: &Path) -> Result<PdfDocumentInfo> {
    let metadata = doc.metadata();
    let read_tag = |tag| {
        metadata
            .get(tag)
            .map(|t| t.value().to_string())
            .filter(|s| !s.trim().is_empty())
    };

    let mut pages = Vec::with_capacity(doc.pages().len() as usize);
    for (idx, page) in doc.pages().iter().enumerate() {
        let rotation_degrees = match page.rotation() {
            Ok(PdfPageRenderRotation::Degrees90) => 90,
            Ok(PdfPageRenderRotation::Degrees180) => 180,
            Ok(PdfPageRenderRotation::Degrees270) => 270,
            _ => 0,
        };
        pages.push(PdfPageInfo {
            page_number: (idx + 1) as u32,
            width_pt: page.width().value,
            height_pt: page.height().value,
            rotation_degrees,
        });
    }

    Ok(PdfDocumentInfo {
        path: path.to_string_lossy().into_owned(),
        file_size_bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        page_count: pages.len() as u32,
        title: read_tag(PdfDocumentMetadataTagType::Title),
        author: read_tag(PdfDocumentMetadataTagType::Author),
        pages,
    })
}

/// Renders a single 1-based page to PNG at the requested DPI.
pub fn render_page_png(path: &Path, page_number: u32, dpi: u32) -> Result<RenderedPage> {
    let dpi = dpi.clamp(24, 600);
    render_png(path, page_number, move |page| page_width_px(page, dpi))
}

/// Renders a lightweight thumbnail, `max_width` pixels wide, for the sidebar rail.
pub fn render_thumbnail_png(path: &Path, page_number: u32, max_width: u32) -> Result<RenderedPage> {
    render_png(path, page_number, move |_| max_width.clamp(64, 480) as i32)
}

/// Draws a page of the open document as PNG.
fn render_png(
    path: &Path,
    page_number: u32,
    target_width: impl FnOnce(&PdfPage<'_>) -> i32 + Send + 'static,
) -> Result<RenderedPage> {
    let page_index = page_index(page_number)?;
    let path = path.to_path_buf();
    let rgba = with_engine(move |engine| {
        let doc = engine.document(&path)?;
        let page = doc
            .pages()
            .get(page_index)
            .map_err(|e| ShiftDeckError::Pdf(format!("Pagina {page_number} non trovata: {e}")))?;
        let width = target_width(&page);
        render_rgba(&page, width)
    })?;

    // Encoding happens on the caller's thread so it never blocks the next render.
    let (width_px, height_px) = rgba.dimensions();
    let mut png_bytes = Vec::new();
    DynamicImage::ImageRgba8(rgba)
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| ShiftDeckError::Image(format!("Codifica PNG fallita: {e}")))?;

    Ok(RenderedPage {
        page_number,
        width_px,
        height_px,
        png_bytes,
    })
}

/// Prepares a PDF held in memory for printing and returns its number of pages.
pub fn print_open(bytes: Vec<u8>) -> Result<u32> {
    with_engine(move |engine| {
        let document = engine
            .pdfium()?
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| ShiftDeckError::Pdf(format!("Preparazione stampa fallita: {e}")))?;
        let pages = document.pages().len() as u32;
        engine.printing = Some(document);
        Ok(pages)
    })
}

/// Renders one page of the document being printed as JPEG.
pub fn print_page(page_number: u32, dpi: u32) -> Result<Vec<u8>> {
    let index = page_index(page_number)?;
    let rgba = with_engine(move |engine| {
        let document = engine
            .printing
            .as_ref()
            .ok_or_else(|| ShiftDeckError::Pdf("Nessuna stampa in corso".into()))?;
        let page = document
            .pages()
            .get(index)
            .map_err(|e| ShiftDeckError::Pdf(format!("Pagina {page_number} non trovata: {e}")))?;
        render_rgba(&page, page_width_px(&page, dpi.clamp(72, 300)))
    })?;
    encode_jpeg(&DynamicImage::ImageRgba8(rgba), 92)
}

/// Forgets the document prepared for printing.
pub fn print_close() -> Result<()> {
    with_engine(|engine| {
        engine.printing = None;
        Ok(())
    })
}

/// Converts a page number (from 1) to the index PDFium uses (from 0).
fn page_index(page_number: u32) -> Result<u16> {
    page_number
        .checked_sub(1)
        .and_then(|idx| u16::try_from(idx).ok())
        .ok_or_else(|| {
            ShiftDeckError::InvalidArgument(format!("Numero pagina {page_number} fuori limite"))
        })
}

/// Exports selected (or all) pages of a PDF to PNG/JPG/WebP files atomically.
pub fn pdf_to_images(
    input: &Path,
    output_dir: &Path,
    options: &PdfExportOptions,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Vec<PathBuf>> {
    let input = input.to_path_buf();
    let output_dir = output_dir.to_path_buf();
    let options = options.clone();
    with_engine(move |engine| {
        let doc = engine.load(&input)?;
        export_pages(&doc, &input, &output_dir, &options, cancel)
    })
}

/// Saves the chosen pages as images.
fn export_pages(
    doc: &PdfDocument<'_>,
    input: &Path,
    output_dir: &Path,
    options: &PdfExportOptions,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Vec<PathBuf>> {
    let total = doc.pages().len() as u32;
    if total == 0 {
        return Err(ShiftDeckError::Pdf("Il PDF non contiene pagine".into()));
    }

    let selected: Vec<u32> = match &options.pages {
        Some(list) if !list.is_empty() => {
            for &p in list {
                if p == 0 || p > total {
                    return Err(ShiftDeckError::InvalidArgument(format!(
                        "Pagina {p} fuori intervallo (1..={total})"
                    )));
                }
            }
            list.clone()
        }
        _ => (1..=total).collect(),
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
    let ext = match options.format {
        PdfExportFormat::Png => "png",
        PdfExportFormat::Jpg => "jpg",
        PdfExportFormat::Webp => "webp",
    };

    let dpi = options.dpi.clamp(36, 600);
    let mut outputs = Vec::with_capacity(selected.len());

    for page_num in selected {
        if cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Err(ShiftDeckError::Cancelled);
        }

        let page = doc
            .pages()
            .get(page_index(page_num)?)
            .map_err(|e| ShiftDeckError::Pdf(format!("Pagina {page_num} non trovata: {e}")))?;
        let rgba = render_rgba(&page, page_width_px(&page, dpi))?;
        let img = DynamicImage::ImageRgba8(rgba);

        let mut encoded = Vec::new();
        match options.format {
            PdfExportFormat::Png => {
                img.write_to(&mut Cursor::new(&mut encoded), ImageFormat::Png)
                    .map_err(|e| ShiftDeckError::Image(format!("Codifica PNG fallita: {e}")))?;
            }
            PdfExportFormat::Jpg => {
                let rgb = img.to_rgb8();
                let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(
                    &mut encoded,
                    options.quality.clamp(1, 100),
                );
                enc.encode_image(&rgb)
                    .map_err(|e| ShiftDeckError::Image(format!("Codifica JPG fallita: {e}")))?;
            }
            PdfExportFormat::Webp => {
                img.write_to(&mut Cursor::new(&mut encoded), ImageFormat::WebP)
                    .map_err(|e| ShiftDeckError::Image(format!("Codifica WebP fallita: {e}")))?;
            }
        }

        let desired = output_dir.join(format!("{stem}_p{page_num:03}.{ext}"));
        let final_path = non_destructive_path(&desired, options.overwrite);
        let written = write_bytes_atomic(&final_path, &encoded, options.overwrite)?;
        outputs.push(written);
    }

    Ok(outputs)
}

/// Width in pixels of a page at the given resolution.
fn page_width_px(page: &PdfPage<'_>, dpi: u32) -> i32 {
    ((page.width().value / 72.0) * dpi as f32)
        .round()
        .clamp(1.0, 12_000.0) as i32
}

/// Draws a page into memory.
fn render_rgba(page: &PdfPage<'_>, width_px: i32) -> Result<RgbaImage> {
    let config = PdfRenderConfig::new()
        .set_target_width(width_px)
        .render_form_data(true)
        .render_annotations(true);
    let bitmap = page
        .render_with_config(&config)
        .map_err(|e| ShiftDeckError::Pdf(format!("Rendering pagina PDFium fallito: {e}")))?;
    RgbaImage::from_raw(
        bitmap.width() as u32,
        bitmap.height() as u32,
        bitmap.as_rgba_bytes(),
    )
    .ok_or_else(|| ShiftDeckError::Image("Buffer bitmap PDFium non valido".into()))
}
