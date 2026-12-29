use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use crossbeam_channel::bounded;
use serde::{Deserialize, Serialize};

use crate::converter::{
    convert_image, convert_video, ImageConvertOptions, ImageFormatOut, VideoConvertMode,
    VideoConvertOptions,
};
use crate::error::{Result, ShiftDeckError};
use crate::pdf::{
    images_to_pdf, parse_page_selection, pdf_extract_pages, pdf_info, pdf_merge, pdf_split_pages,
    pdf_to_images, ImagesToPdfMode, PdfExportFormat, PdfExportOptions,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchTargetFormat {
    SinglePdf,
    SeparatePdfs,
    Png,
    Jpg,
    Webp,
    Gif,
    PngFrames,
    JpgFrames,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchConvertRequest {
    pub inputs: Vec<PathBuf>,
    pub output_dir: PathBuf,
    pub target: BatchTargetFormat,
    /// Quality 1..=100 for JPG / PDF JPEG compression.
    pub quality: u8,
    /// DPI for PDF -> image export.
    pub dpi: u32,
    /// FPS for video -> GIF / frames.
    pub fps: f32,
    /// Optional max width resize.
    pub max_width: Option<u32>,
    /// Optional page selection expression for PDF operations (e.g. `"1, 3-4"`).
    #[serde(default)]
    pub page_range: Option<String>,
    /// When splitting/extracting PDF pages, `true` writes a single PDF with the chosen pages
    /// instead of one file per page.
    #[serde(default)]
    pub extract_as_single_pdf: bool,
    pub optimize_png: bool,
    pub overwrite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchProgress {
    pub completed: usize,
    pub total: usize,
    pub current_file: String,
    pub succeeded: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchItemResult {
    pub input: String,
    pub outputs: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSummary {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub outputs: Vec<String>,
    pub items: Vec<BatchItemResult>,
}

/// Executes a batch conversion using a bounded worker pool capped to physical CPU cores
/// (preventing OOM on large image/video batches) with full cancellation support.
pub fn run_batch_convert<F>(
    req: &BatchConvertRequest,
    cancel: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<BatchSummary>
where
    F: FnMut(BatchProgress),
{
    if req.inputs.is_empty() {
        return Err(ShiftDeckError::InvalidArgument(
            "Nessun file selezionato per la conversione".into(),
        ));
    }
    if !req.output_dir.exists() {
        std::fs::create_dir_all(&req.output_dir).map_err(|source| ShiftDeckError::Io {
            path: req.output_dir.clone(),
            source,
        })?;
    }

    // Handle combined single-PDF output cleanly (all PDFs -> merge; images -> single PDF).
    if req.target == BatchTargetFormat::SinglePdf {
        if cancel.load(Ordering::Relaxed) {
            return Err(ShiftDeckError::Cancelled);
        }
        let all_pdfs = req.inputs.iter().all(|p| is_ext(p, &["pdf"]));
        let first_stem = req.inputs[0]
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "shiftdeck_bundle".to_string());
        let suffix = if all_pdfs { "merged" } else { "bundle" };
        let out_file = req.output_dir.join(format!("{first_stem}_{suffix}.pdf"));

        on_progress(BatchProgress {
            completed: 0,
            total: 1,
            current_file: out_file.to_string_lossy().into_owned(),
            succeeded: 0,
            failed: 0,
        });

        let res = if all_pdfs {
            pdf_merge(&req.inputs, &out_file, req.overwrite).map(|p| vec![p])
        } else {
            images_to_pdf(
                &req.inputs,
                &out_file,
                ImagesToPdfMode::SinglePdf,
                req.quality,
                req.overwrite,
            )
        };

        return match res {
            Ok(paths) => {
                let out_strs: Vec<String> = paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                on_progress(BatchProgress {
                    completed: 1,
                    total: 1,
                    current_file: out_file.to_string_lossy().into_owned(),
                    succeeded: 1,
                    failed: 0,
                });
                Ok(BatchSummary {
                    total: req.inputs.len(),
                    succeeded: req.inputs.len(),
                    failed: 0,
                    cancelled: false,
                    outputs: out_strs.clone(),
                    items: vec![BatchItemResult {
                        input: format!("{} file", req.inputs.len()),
                        outputs: out_strs,
                        error: None,
                    }],
                })
            }
            Err(e) => Ok(BatchSummary {
                total: req.inputs.len(),
                succeeded: 0,
                failed: req.inputs.len(),
                cancelled: matches!(e, ShiftDeckError::Cancelled),
                outputs: Vec::new(),
                items: vec![BatchItemResult {
                    input: format!("{} file", req.inputs.len()),
                    outputs: Vec::new(),
                    error: Some(e.to_string()),
                }],
            }),
        };
    }

    let worker_count = num_cpus::get_physical().clamp(1, 8).min(req.inputs.len());
    let (job_tx, job_rx) = bounded::<(usize, PathBuf)>(worker_count * 2);
    let (res_tx, res_rx) = bounded::<(usize, BatchItemResult)>(worker_count * 2);

    let req_arc = Arc::new(req.clone());
    let mut handles = Vec::with_capacity(worker_count);

    for _ in 0..worker_count {
        let rx = job_rx.clone();
        let tx = res_tx.clone();
        let cancel_worker = Arc::clone(&cancel);
        let req_worker = Arc::clone(&req_arc);
        handles.push(thread::spawn(move || {
            for (idx, path) in rx {
                if cancel_worker.load(Ordering::Relaxed) {
                    let _ = tx.send((
                        idx,
                        BatchItemResult {
                            input: path.to_string_lossy().into_owned(),
                            outputs: Vec::new(),
                            error: Some(ShiftDeckError::Cancelled.to_string()),
                        },
                    ));
                    continue;
                }
                let item = process_single_item(&path, &req_worker, Arc::clone(&cancel_worker));
                let _ = tx.send((idx, item));
            }
        }));
    }
    drop(job_rx);
    drop(res_tx);

    // Feeder thread so bounded channel provides true backpressure without deadlocking main thread.
    let inputs_for_feeder = req.inputs.clone();
    let feeder = thread::spawn(move || {
        for (idx, path) in inputs_for_feeder.into_iter().enumerate() {
            if job_tx.send((idx, path)).is_err() {
                break;
            }
        }
    });

    let total = req.inputs.len();
    let mut completed = 0usize;
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut all_outputs = Vec::new();
    let mut indexed_items: Vec<(usize, BatchItemResult)> = Vec::with_capacity(total);

    for (idx, item) in res_rx {
        completed += 1;
        if item.error.is_none() {
            succeeded += 1;
            all_outputs.extend(item.outputs.clone());
        } else {
            failed += 1;
        }
        on_progress(BatchProgress {
            completed,
            total,
            current_file: item.input.clone(),
            succeeded,
            failed,
        });
        indexed_items.push((idx, item));
    }

    let _ = feeder.join();
    for h in handles {
        let _ = h.join();
    }

    indexed_items.sort_by_key(|(idx, _)| *idx);
    let items = indexed_items.into_iter().map(|(_, item)| item).collect();

    Ok(BatchSummary {
        total,
        succeeded,
        failed,
        cancelled: cancel.load(Ordering::Relaxed),
        outputs: all_outputs,
        items,
    })
}

/// Converts one file of the batch and returns the files it created.
fn process_single_item(
    input: &PathBuf,
    req: &BatchConvertRequest,
    cancel: Arc<AtomicBool>,
) -> BatchItemResult {
    let input_str = input.to_string_lossy().into_owned();
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".to_string());

    let res: Result<Vec<PathBuf>> = if is_ext(input, &["pdf"]) {
        match req.target {
            BatchTargetFormat::SeparatePdfs => {
                let info = pdf_info(input);
                let selected_pages = match (&req.page_range, info) {
                    (Some(spec), Ok(doc_info)) if !spec.trim().is_empty() => {
                        match parse_page_selection(spec, doc_info.page_count) {
                            Ok(pages) => Some(pages),
                            Err(e) => {
                                return BatchItemResult {
                                    input: input_str,
                                    outputs: Vec::new(),
                                    error: Some(e.to_string()),
                                };
                            }
                        }
                    }
                    _ => None,
                };

                if req.extract_as_single_pdf {
                    let pages = match selected_pages {
                        Some(p) => p,
                        None => match pdf_info(input) {
                            Ok(d) => (1..=d.page_count).collect(),
                            Err(e) => {
                                return BatchItemResult {
                                    input: input_str,
                                    outputs: Vec::new(),
                                    error: Some(e.to_string()),
                                };
                            }
                        },
                    };
                    let out_file = req.output_dir.join(format!("{stem}_estratto.pdf"));
                    pdf_extract_pages(input, &out_file, &pages, req.overwrite).map(|p| vec![p])
                } else {
                    pdf_split_pages(
                        input,
                        &req.output_dir,
                        selected_pages.as_deref(),
                        req.overwrite,
                    )
                }
            }
            BatchTargetFormat::Png | BatchTargetFormat::Jpg | BatchTargetFormat::Webp => {
                let format = match req.target {
                    BatchTargetFormat::Png => PdfExportFormat::Png,
                    BatchTargetFormat::Jpg => PdfExportFormat::Jpg,
                    _ => PdfExportFormat::Webp,
                };
                let selected_pages = match (&req.page_range, pdf_info(input)) {
                    (Some(spec), Ok(doc_info)) if !spec.trim().is_empty() => {
                        match parse_page_selection(spec, doc_info.page_count) {
                            Ok(pages) => Some(pages),
                            Err(e) => {
                                return BatchItemResult {
                                    input: input_str,
                                    outputs: Vec::new(),
                                    error: Some(e.to_string()),
                                };
                            }
                        }
                    }
                    _ => None,
                };
                pdf_to_images(
                    input,
                    &req.output_dir,
                    &PdfExportOptions {
                        dpi: req.dpi,
                        format,
                        quality: req.quality,
                        pages: selected_pages,
                        overwrite: req.overwrite,
                    },
                    Some(cancel),
                )
            }
            _ => Err(ShiftDeckError::InvalidArgument(
                "Per un PDF scegli PDF unico (unisci), Estrai / Dividi PDF, PNG, JPG o WEBP".into(),
            )),
        }
    } else if is_ext(input, &["mp4", "mov", "mkv", "webm", "avi", "m4v"]) {
        let mode = match req.target {
            BatchTargetFormat::Gif => VideoConvertMode::Gif,
            BatchTargetFormat::Png | BatchTargetFormat::PngFrames => VideoConvertMode::PngFrames,
            BatchTargetFormat::Jpg | BatchTargetFormat::JpgFrames => VideoConvertMode::JpgFrames,
            _ => {
                return BatchItemResult {
                    input: input_str,
                    outputs: Vec::new(),
                    error: Some(
                        "Per i video scegli GIF, PNG (frame) o JPG (frame)".into(),
                    ),
                };
            }
        };
        let out_path = if mode == VideoConvertMode::Gif {
            req.output_dir.join(format!("{stem}.gif"))
        } else {
            req.output_dir.clone()
        };
        convert_video(
            input,
            &out_path,
            &VideoConvertOptions {
                mode,
                fps: req.fps,
                max_width: req.max_width,
                quality: req.quality,
                start_seconds: None,
                duration_seconds: None,
                max_frames: Some(500),
                overwrite: req.overwrite,
            },
            Some(cancel),
        )
    } else {
        match req.target {
            BatchTargetFormat::SeparatePdfs => images_to_pdf(
                std::slice::from_ref(input),
                &req.output_dir,
                ImagesToPdfMode::SeparatePdfs,
                req.quality,
                req.overwrite,
            ),
            BatchTargetFormat::Png | BatchTargetFormat::Jpg | BatchTargetFormat::Webp => {
                let format = match req.target {
                    BatchTargetFormat::Png => ImageFormatOut::Png,
                    BatchTargetFormat::Jpg => ImageFormatOut::Jpg,
                    _ => ImageFormatOut::Webp,
                };
                let out_path = req.output_dir.join(format!("{stem}.{}", format.extension()));
                convert_image(
                    input,
                    &out_path,
                    &ImageConvertOptions {
                        format,
                        quality: req.quality,
                        max_width: req.max_width,
                        max_height: None,
                        optimize_png: req.optimize_png,
                        overwrite: req.overwrite,
                    },
                )
                .map(|p| vec![p])
            }
            _ => Err(ShiftDeckError::InvalidArgument(
                "Formato di destinazione non supportato per immagini".into(),
            )),
        }
    };

    match res {
        Ok(paths) => BatchItemResult {
            input: input_str,
            outputs: paths
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            error: None,
        },
        Err(e) => BatchItemResult {
            input: input_str,
            outputs: Vec::new(),
            error: Some(e.to_string()),
        },
    }
}

/// Compares the extension of a file, ignoring case.
fn is_ext(path: &std::path::Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let lower = e.to_ascii_lowercase();
            allowed.iter().any(|&a| a == lower)
        })
        .unwrap_or(false)
}
