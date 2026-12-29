//! Diamond ShiftDeck — Tauri v2 Desktop Entrypoint & IPC Bridge.
//!
//! Single-binary routing:
//! - `--headless --to <fmt> <files...>`: executes offline conversion via `shiftdeck-core`
//!   without starting WebView2 and displays a native Windows notification.
//! - `--quick-convert <files...>`: opens a compact centered conversion window (or hands off
//!   paths to the existing instance in `< 20ms` via Windows Named Pipe).
//! - Default / `.pdf`: opens the main editorial PDF Viewer & Studio window.
//!
//! Security:
//! - The interface cannot reach the network (WebView2 CSP `connect-src 'none'`). The only request
//!   is the manual update check in `updates.rs`.
//! - Headless Windows notifications pass text via environment variables (zero script interpolation).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod context_menu;
mod updates;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use shiftdeck_core::converter::image_pipeline::inspect_image;
use shiftdeck_core::converter::video_pipeline::{ffmpeg_available, inspect_video, VideoWarning};
use shiftdeck_core::embedded::{self, app_data_dir};
use shiftdeck_core::fs_safe::{read_all_release_handle, write_bytes_atomic};
use shiftdeck_core::ipc::{
    start_primary_pipe_listener, try_forward_to_primary, SingleInstancePayload,
};
use shiftdeck_core::pdf::annotations::AnnotationPoint;
use shiftdeck_core::pdf::{
    load_picture, pdf_apply_edits, pdf_edited_bytes, pdf_info, pdf_open, pdfium_available,
    print_close, print_open, print_page, render_page_png, render_thumbnail_png, PdfDocumentInfo,
    PdfEdits, Picture, RenderedPage,
};
use shiftdeck_core::queue::{
    run_batch_convert, BatchConvertRequest, BatchSummary, BatchTargetFormat,
};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize)]
struct RenderedPageDto {
    page_number: u32,
    width_px: u32,
    height_px: u32,
    data_url: String,
}

#[derive(Debug, Clone, Serialize)]
struct MediaFileEntry {
    path: String,
    name: String,
    ext: String,
    kind: String,
    file_size_bytes: u64,
    detail: String,
    warnings: Vec<VideoWarning>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedSignature {
    id: String,
    label: String,
    strokes: Vec<Vec<AnnotationPoint>>,
    created_at: String,
}

#[derive(Debug, Clone, Serialize)]
struct LaunchContext {
    version: String,
    /// Single-file build, as opposed to the installed one.
    portable: bool,
    mode: String,
    initial_target: Option<String>,
    paths: Vec<String>,
    pdfium_ready: bool,
    ffmpeg_ready: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct BatchConvertPayload {
    inputs: Vec<String>,
    output_dir: String,
    target: BatchTargetFormat,
    quality: u8,
    dpi: u32,
    fps: f32,
    max_width: Option<u32>,
    #[serde(default)]
    page_range: Option<String>,
    #[serde(default)]
    extract_as_single_pdf: bool,
    optimize_png: bool,
    overwrite: bool,
}

struct AppState {
    initial_mode: String,
    initial_target: Option<String>,
    initial_paths: Vec<String>,
    active_cancel: Mutex<Option<Arc<AtomicBool>>>,
}

/// Tells the interface how the app was started and what is available.
#[tauri::command]
fn get_launch_context(app: AppHandle, state: State<'_, AppState>) -> LaunchContext {
    LaunchContext {
        version: app.package_info().version.to_string(),
        portable: cfg!(feature = "portable"),
        mode: state.initial_mode.clone(),
        initial_target: state.initial_target.clone(),
        paths: state.initial_paths.clone(),
        pdfium_ready: pdfium_available(),
        ffmpeg_ready: ffmpeg_available(),
    }
}

/// Runs blocking core work off the async runtime and flattens its errors for the frontend.
async fn blocking<T, F>(job: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> shiftdeck_core::error::Result<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

impl From<RenderedPage> for RenderedPageDto {
    fn from(page: RenderedPage) -> Self {
        Self {
            page_number: page.page_number,
            width_px: page.width_px,
            height_px: page.height_px,
            data_url: format!("data:image/png;base64,{}", BASE64.encode(&page.png_bytes)),
        }
    }
}

/// Opens a PDF and returns its pages.
#[tauri::command]
async fn cmd_pdf_open(path: PathBuf) -> Result<PdfDocumentInfo, String> {
    blocking(move || pdf_open(&path)).await
}

/// Draws a page for the viewer.
#[tauri::command]
async fn cmd_pdf_render_page(
    path: PathBuf,
    page_number: u32,
    dpi: u32,
) -> Result<RenderedPageDto, String> {
    blocking(move || render_page_png(&path, page_number, dpi).map(Into::into)).await
}

/// Draws a small preview of a page.
#[tauri::command]
async fn cmd_pdf_render_thumbnail(
    path: PathBuf,
    page_number: u32,
    max_width: u32,
) -> Result<RenderedPageDto, String> {
    blocking(move || render_thumbnail_png(&path, page_number, max_width).map(Into::into)).await
}

/// Writes all pending page and annotation edits. The input is only replaced when it is
/// also the output.
#[tauri::command]
async fn cmd_pdf_apply_edits(
    input: PathBuf,
    output: PathBuf,
    edits: PdfEdits,
) -> Result<String, String> {
    blocking(move || pdf_apply_edits(&input, &output, &edits, true))
        .await
        .map(|written| written.to_string_lossy().into_owned())
}

/// Reads a picture to place on a page.
#[tauri::command]
async fn cmd_load_picture(path: PathBuf) -> Result<Picture, String> {
    blocking(move || load_picture(&path)).await
}

/// Starts printing the PDF as shown, unsaved edits included. Nothing is written to disk.
#[tauri::command]
async fn cmd_print_open(input: PathBuf, edits: PdfEdits) -> Result<u32, String> {
    blocking(move || print_open(pdf_edited_bytes(&input, &edits)?)).await
}

/// Draws one page of the document being printed.
#[tauri::command]
async fn cmd_print_page(page_number: u32, dpi: u32) -> Result<tauri::ipc::Response, String> {
    blocking(move || print_page(page_number, dpi))
        .await
        .map(tauri::ipc::Response::new)
}

/// Frees the memory used for printing.
#[tauri::command]
async fn cmd_print_close() -> Result<(), String> {
    blocking(print_close).await
}

/// Describes the files added to the converter.
#[tauri::command]
async fn cmd_inspect_media_files(paths: Vec<String>, fps: f32) -> Result<Vec<MediaFileEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut entries = Vec::with_capacity(paths.len());
        for raw in paths {
            let pb = PathBuf::from(&raw);
            let name = pb
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| raw.clone());
            let ext = pb
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            let file_size_bytes = fs::metadata(&pb).map(|m| m.len()).unwrap_or(0);

            let (kind, detail, warnings) = match ext.as_str() {
                "pdf" => match pdf_info(&pb) {
                    Ok(info) => (
                        "pdf".to_string(),
                        format!("{} pag.", info.page_count),
                        Vec::new(),
                    ),
                    Err(e) => ("pdf".to_string(), e.to_string(), Vec::new()),
                },
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" | "ico" | "gif" => {
                    match inspect_image(&pb) {
                        Ok(info) => {
                            let rot = if info.exif_orientation > 1 {
                                format!(" · EXIF {}", info.exif_orientation)
                            } else {
                                String::new()
                            };
                            (
                                "image".to_string(),
                                format!("{}×{}{rot}", info.width, info.height),
                                Vec::new(),
                            )
                        }
                        Err(_) => ("image".to_string(), ext.to_uppercase(), Vec::new()),
                    }
                }
                "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" => match inspect_video(&pb, fps) {
                    Ok(info) => {
                        let dims = match (info.width, info.height) {
                            (Some(w), Some(h)) => format!(" · {w}×{h}"),
                            _ => String::new(),
                        };
                        (
                            "video".to_string(),
                            format!("{:.1} s{dims}", info.duration_seconds),
                            info.warnings,
                        )
                    }
                    Err(_) => ("video".to_string(), ext.to_uppercase(), Vec::new()),
                },
                _ => ("other".to_string(), ext.to_uppercase(), Vec::new()),
            };

            entries.push(MediaFileEntry {
                path: raw,
                name,
                ext,
                kind,
                file_size_bytes,
                detail,
                warnings,
            });
        }
        Ok(entries)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Converts the files, reporting progress to the interface.
#[tauri::command]
async fn cmd_run_batch_convert(
    payload: BatchConvertPayload,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BatchSummary, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = state.active_cancel.lock() {
        *guard = Some(Arc::clone(&cancel));
    }

    let req = BatchConvertRequest {
        inputs: payload.inputs.into_iter().map(PathBuf::from).collect(),
        output_dir: PathBuf::from(payload.output_dir),
        target: payload.target,
        quality: payload.quality,
        dpi: payload.dpi,
        fps: payload.fps,
        max_width: payload.max_width,
        page_range: payload.page_range,
        extract_as_single_pdf: payload.extract_as_single_pdf,
        optimize_png: payload.optimize_png,
        overwrite: payload.overwrite,
    };

    let app_for_events = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        run_batch_convert(&req, cancel, |progress| {
            let _ = app_for_events.emit("shiftdeck://batch-progress", progress);
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?;

    if let Ok(mut guard) = state.active_cancel.lock() {
        *guard = None;
    }
    res
}

/// Asks the running conversion to stop.
#[tauri::command]
fn cmd_cancel_batch_convert(state: State<'_, AppState>) {
    if let Ok(guard) = state.active_cancel.lock() {
        if let Some(ref flag) = *guard {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// File with the saved signatures.
fn signatures_store_path() -> PathBuf {
    app_data_dir().join("signatures.json")
}

/// Reads the saved signatures.
#[tauri::command]
fn cmd_list_signatures() -> Result<Vec<SavedSignature>, String> {
    let path = signatures_store_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = read_all_release_handle(&path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

/// Adds a signature to the saved ones.
#[tauri::command]
fn cmd_save_signature(
    label: String,
    strokes: Vec<Vec<AnnotationPoint>>,
) -> Result<SavedSignature, String> {
    let mut list = cmd_list_signatures().unwrap_or_default();
    let clean_label = if label.trim().is_empty() {
        format!("Firma {}", list.len() + 1)
    } else {
        label.trim().to_string()
    };
    let created_at = format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    let sig = SavedSignature {
        id: uuid::Uuid::new_v4().to_string(),
        label: clean_label,
        strokes,
        created_at,
    };
    list.push(sig.clone());
    let encoded = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
    write_bytes_atomic(&signatures_store_path(), &encoded, true).map_err(|e| e.to_string())?;
    Ok(sig)
}

/// Deletes a saved signature.
#[tauri::command]
fn cmd_delete_signature(id: String) -> Result<(), String> {
    let mut list = cmd_list_signatures().unwrap_or_default();
    list.retain(|s| s.id != id);
    let encoded = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
    write_bytes_atomic(&signatures_store_path(), &encoded, true).map_err(|e| e.to_string())?;
    Ok(())
}

/// Opens a folder, or shows a file inside its folder.
#[tauri::command]
fn cmd_reveal_in_explorer(path: String) -> Result<(), String> {
    let pb = PathBuf::from(&path);
    #[cfg(windows)]
    {
        if pb.is_dir() {
            Command::new("explorer.exe")
                .arg(pb.as_os_str())
                .spawn()
                .map_err(|e| e.to_string())?;
        } else {
            let mut arg = std::ffi::OsString::from("/select,");
            arg.push(pb.as_os_str());
            Command::new("explorer.exe")
                .arg(arg)
                .spawn()
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Opens the folder with the full license texts, shipped with both builds.
#[tauri::command]
async fn cmd_open_licenses() -> Result<(), String> {
    let dir = blocking(|| match embedded::unpack_licenses() {
        Some(unpacked) => unpacked,
        // Installed app: they are next to the executable.
        None => Ok(std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("licenses")))
            .unwrap_or_default()),
    })
    .await?;
    cmd_reveal_in_explorer(dir.to_string_lossy().into_owned())
}

/// Shows a lightweight Windows notification after a headless Explorer conversion finishes.
/// Passes title and body strictly via environment variables (never interpolated into code)
/// to eliminate any possibility of PowerShell command injection from crafted filenames.
#[cfg(windows)]
fn show_windows_headless_notification(title: &str, body: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const NOTIFY_SCRIPT: &str = "\
        Add-Type -AssemblyName System.Windows.Forms; \
        $n = New-Object System.Windows.Forms.NotifyIcon; \
        $n.Icon = [System.Drawing.SystemIcons]::Information; \
        $n.Visible = $true; \
        $n.ShowBalloonTip(3500, $env:SHIFTDECK_NOTIFY_TITLE, $env:SHIFTDECK_NOTIFY_BODY, [System.Windows.Forms.ToolTipIcon]::Info); \
        Start-Sleep -Milliseconds 3800; \
        $n.Dispose()";
    let _ = Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", NOTIFY_SCRIPT])
        .env("SHIFTDECK_NOTIFY_TITLE", title)
        .env("SHIFTDECK_NOTIFY_BODY", body)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

#[cfg(not(windows))]
fn show_windows_headless_notification(_title: &str, _body: &str) {}

/// Reads mode, format and files from the command line.
fn parse_launch_args() -> (String, Option<String>, Vec<PathBuf>) {
    let mut mode = "viewer".to_string();
    let mut initial_target: Option<String> = None;
    let mut paths = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--quick-convert" {
            mode = "quick-convert".to_string();
        } else if arg == "--split-pdf" {
            mode = "quick-convert".to_string();
            initial_target = Some("separate_pdfs".to_string());
        } else if arg == "--headless" {
            mode = "headless".to_string();
        } else if arg == "--to" {
            if let Some(val) = args.next() {
                initial_target = Some(val.to_string_lossy().to_ascii_lowercase());
            }
        } else if !arg.to_string_lossy().starts_with("--") {
            let p = PathBuf::from(&arg);
            if p.exists() {
                paths.push(p);
            }
        }
    }
    (mode, initial_target, paths)
}

/// Output format requested with `--to`.
fn target_from_str(s: Option<&str>) -> BatchTargetFormat {
    match s {
        Some("separate_pdfs") => BatchTargetFormat::SeparatePdfs,
        Some("png") => BatchTargetFormat::Png,
        Some("jpg") | Some("jpeg") => BatchTargetFormat::Jpg,
        Some("webp") => BatchTargetFormat::Webp,
        Some("gif") => BatchTargetFormat::Gif,
        Some("png_frames") => BatchTargetFormat::PngFrames,
        Some("jpg_frames") => BatchTargetFormat::JpgFrames,
        _ => BatchTargetFormat::SinglePdf,
    }
}

/// Files added to the portable build by `scripts/build-portable.mjs`.
#[cfg(feature = "portable")]
static EMBEDDED_FILES: &[embedded::EmbeddedFile] = include!(env!(
    "SHIFTDECK_PORTABLE_FILES",
    "use `pnpm build:portable` to build the portable app"
));

/// Chooses between silent conversion, handing the files to a running copy, and opening a window.
fn main() {
    // Must come first: everything below may need PDFium or FFmpeg.
    #[cfg(feature = "portable")]
    embedded::register(EMBEDDED_FILES);

    let (mode, initial_target, paths) = parse_launch_args();

    // Headless batch execution path (invoked from Windows 11 context menu without launching GUI).
    if mode == "headless" && !paths.is_empty() {
        let out_dir = paths[0]
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let target = target_from_str(initial_target.as_deref());
        let fps = if matches!(target, BatchTargetFormat::PngFrames | BatchTargetFormat::JpgFrames) {
            1.0
        } else {
            10.0
        };
        let req = BatchConvertRequest {
            inputs: paths,
            output_dir: out_dir,
            target,
            quality: 90,
            dpi: 150,
            fps,
            max_width: if target == BatchTargetFormat::Gif {
                Some(720)
            } else {
                None
            },
            page_range: None,
            extract_as_single_pdf: false,
            optimize_png: false,
            overwrite: false,
        };
        match run_batch_convert(&req, Arc::new(AtomicBool::new(false)), |_| {}) {
            Ok(summary) if summary.failed == 0 => {
                show_windows_headless_notification(
                    "Diamond ShiftDeck",
                    &format!("Conversione completata: {} file creati.", summary.outputs.len()),
                );
            }
            Ok(summary) => {
                show_windows_headless_notification(
                    "Diamond ShiftDeck",
                    &format!(
                        "Completata con {} errori ({} creati).",
                        summary.failed,
                        summary.outputs.len()
                    ),
                );
            }
            Err(e) => {
                show_windows_headless_notification("Diamond ShiftDeck · Errore", &e.to_string());
            }
        }
        return;
    }

    // Windows Single-Instance Named Pipe aggregation (<20ms handoff when selecting 20 files).
    if !paths.is_empty() {
        let pipe_mode = if initial_target.as_deref() == Some("separate_pdfs") {
            "split-pdf".to_string()
        } else {
            mode.clone()
        };
        let payload = SingleInstancePayload {
            mode: pipe_mode,
            paths: paths.clone(),
        };
        if let Ok(true) = try_forward_to_primary(&payload) {
            return;
        }
    }

    // Housekeeping that must not delay the window.
    updates::clean_up();
    std::thread::spawn(context_menu::follow_moved_app);

    let initial_paths: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let is_quick = mode == "quick-convert";

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            initial_mode: mode,
            initial_target,
            initial_paths,
            active_cancel: Mutex::new(None),
        })
        .setup(move |app| {
            if is_quick {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.set_title("Diamond ShiftDeck · Conversione rapida");
                    let _ = win.set_size(tauri::LogicalSize::new(680.0, 560.0));
                    let _ = win.center();
                }
            }

            let handle = app.handle().clone();
            start_primary_pipe_listener(move |incoming| {
                let paths_str: Vec<String> = incoming
                    .paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                let _ = handle.emit(
                    "shiftdeck://incoming-paths",
                    serde_json::json!({
                        "mode": incoming.mode,
                        "paths": paths_str,
                    }),
                );
                if let Some(win) = handle.get_webview_window("main") {
                    let _ = win.unminimize();
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_launch_context,
            cmd_pdf_open,
            cmd_pdf_render_page,
            cmd_pdf_render_thumbnail,
            cmd_pdf_apply_edits,
            cmd_load_picture,
            cmd_print_open,
            cmd_print_page,
            cmd_print_close,
            cmd_inspect_media_files,
            cmd_run_batch_convert,
            cmd_cancel_batch_convert,
            cmd_list_signatures,
            cmd_save_signature,
            cmd_delete_signature,
            context_menu::cmd_context_menu_status,
            context_menu::cmd_set_context_menu,
            context_menu::cmd_set_win11_modern_menu,
            updates::cmd_check_updates,
            updates::cmd_download_update,
            updates::cmd_install_update,
            updates::cmd_open_source_page,
            cmd_reveal_in_explorer,
            cmd_open_licenses,
        ])
        .run(tauri::generate_context!())
        .expect("Errore avvio applicazione Diamond ShiftDeck");
}
