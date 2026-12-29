/**
 * Typed IPC bridge between the React frontend and the offline Rust/Tauri v2 backend.
 * File operations run locally. Only checkUpdates() reaches the network, on request.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open, save } from "@tauri-apps/plugin-dialog";

export interface PdfPageInfo {
  page_number: number;
  width_pt: number;
  height_pt: number;
  rotation_degrees: number;
}

export interface PdfDocumentInfo {
  path: string;
  file_size_bytes: number;
  page_count: number;
  title?: string | null;
  author?: string | null;
  pages: PdfPageInfo[];
}

export interface RenderedPageDto {
  page_number: number;
  width_px: number;
  height_px: number;
  data_url: string;
}

export type AnnotationKind =
  | "highlight"
  | "ink"
  | "rect"
  | "arrow"
  | "text"
  | "signature"
  | "image";

export interface AnnotationPoint {
  x: number;
  y: number;
}

export interface PageAnnotation {
  id: string;
  page_number: number;
  kind: AnnotationKind;
  color: string;
  opacity: number;
  stroke_width: number;
  points: AnnotationPoint[];
  text?: string | null;
  font_size_pt?: number | null;
  /** Clockwise degrees text and pictures are turned, when their page was rotated afterwards. */
  rotation: number;
  /** Data URL, for pictures. */
  image?: string | null;
}

export interface Picture {
  data_url: string;
  width: number;
  height: number;
}

/** Everything a save has to do. `source` is a 1-based page of the input, null for a blank page. */
export interface PdfEdits {
  pages: { source: number | null; rotate: number; width_pt: number; height_pt: number }[];
  annotations: PageAnnotation[];
  flatten: boolean;
}

export type Notify = (text: string, tone?: "info" | "positive" | "negative") => void;

export interface SavedSignature {
  id: string;
  label: string;
  strokes: AnnotationPoint[][];
  created_at: string;
}

export interface MediaFileEntry {
  path: string;
  name: string;
  ext: string;
  kind: "pdf" | "image" | "video" | "other";
  file_size_bytes: number;
  detail: string;
  warnings: { code: string; message: string; suggested_fps: number }[];
}

export type BatchTargetFormat =
  | "single_pdf"
  | "separate_pdfs"
  | "png"
  | "jpg"
  | "webp"
  | "gif"
  | "png_frames"
  | "jpg_frames";

export interface BatchConvertPayload {
  inputs: string[];
  output_dir: string;
  target: BatchTargetFormat;
  quality: number;
  dpi: number;
  fps: number;
  max_width?: number | null;
  page_range?: string | null;
  extract_as_single_pdf?: boolean;
  optimize_png: boolean;
  overwrite: boolean;
}

export interface BatchProgress {
  completed: number;
  total: number;
  current_file: string;
  succeeded: number;
  failed: number;
}

export interface BatchSummary {
  total: number;
  succeeded: number;
  failed: number;
  cancelled: boolean;
  outputs: string[];
  items: { input: string; outputs: string[]; error?: string | null }[];
}

export interface LaunchContext {
  version: string;
  /** Single-file build, as opposed to the installed one. */
  portable: boolean;
  mode: "viewer" | "quick-convert";
  initial_target?: BatchTargetFormat | null;
  paths: string[];
  pdfium_ready: boolean;
  ffmpeg_ready: boolean;
}

export interface ContextMenuStatus {
  registered: boolean;
  win11_modern_registered: boolean;
  /** Only when the app runs from the source repository. */
  win11_modern_available: boolean;
}

export const isTauriRuntime = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** How the app was started and what is available. */
export async function getLaunchContext(): Promise<LaunchContext> {
  if (!isTauriRuntime()) {
    return {
      mode: "viewer",
      paths: [],
      version: "0.0.0",
      portable: false,
      pdfium_ready: true,
      ffmpeg_ready: true,
    };
  }
  return invoke<LaunchContext>("get_launch_context");
}

/** Asks for one PDF. Null when cancelled, like the other dialogs. */
export async function openPdfDialog(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await open({
    multiple: false,
    filters: [{ name: "Documenti PDF", extensions: ["pdf"] }],
  });
  return typeof selected === "string" ? selected : null;
}

/** Asks for the files to convert. */
export async function openMediaFilesDialog(): Promise<string[]> {
  if (!isTauriRuntime()) return [];
  const selected = await open({
    multiple: true,
    filters: [
      {
        name: "PDF, Immagini e Video",
        extensions: [
          "pdf",
          "png",
          "jpg",
          "jpeg",
          "webp",
          "bmp",
          "tif",
          "tiff",
          "mp4",
          "mov",
          "mkv",
          "webm",
          "avi",
          "m4v",
        ],
      },
    ],
  });
  if (Array.isArray(selected)) return selected;
  if (typeof selected === "string") return [selected];
  return [];
}

/** Asks where to put the converted files. */
export async function pickOutputFolderDialog(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await open({ directory: true, multiple: false });
  return typeof selected === "string" ? selected : null;
}

/** Asks the name of a new PDF. */
export async function savePdfAsDialog(defaultName: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await save({
    defaultPath: defaultName,
    filters: [{ name: "Documento PDF", extensions: ["pdf"] }],
  });
  return typeof selected === "string" ? selected : null;
}

/** Opens a PDF and returns its pages and sizes. */
export async function pdfOpen(path: string): Promise<PdfDocumentInfo> {
  return invoke<PdfDocumentInfo>("cmd_pdf_open", { path });
}

/** Draws a page at the given resolution. */
export async function pdfRenderPage(
  path: string,
  pageNumber: number,
  dpi: number
): Promise<RenderedPageDto> {
  return invoke<RenderedPageDto>("cmd_pdf_render_page", {
    path,
    pageNumber,
    dpi,
  });
}

/** Draws the small preview of a page. */
export async function pdfRenderThumbnail(
  path: string,
  pageNumber: number,
  maxWidth = 180
): Promise<RenderedPageDto> {
  return invoke<RenderedPageDto>("cmd_pdf_render_thumbnail", {
    path,
    pageNumber,
    maxWidth,
  });
}

/** Writes every pending change to a PDF in one go. */
export async function pdfApplyEdits(
  input: string,
  output: string,
  edits: PdfEdits
): Promise<string> {
  return invoke<string>("cmd_pdf_apply_edits", { input, output, edits });
}

/** Asks for a picture to place on the page. */
export async function openPictureDialog(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await open({
    multiple: false,
    filters: [{ name: "Immagini", extensions: ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"] }],
  });
  return typeof selected === "string" ? selected : null;
}

/** Reads a picture, reduced if it is very large. */
export async function loadPicture(path: string): Promise<Picture> {
  return invoke<Picture>("cmd_load_picture", { path });
}

/** Prepares the edited PDF for printing and returns its number of pages. */
export async function printOpen(input: string, edits: PdfEdits): Promise<number> {
  return invoke<number>("cmd_print_open", { input, edits });
}

/** One page ready for the printer. */
export async function printPage(pageNumber: number, dpi: number): Promise<Blob> {
  const bytes = await invoke<ArrayBuffer | number[]>("cmd_print_page", { pageNumber, dpi });
  return new Blob([new Uint8Array(bytes)], { type: "image/jpeg" });
}

/** Frees the memory used for printing. */
export async function printClose(): Promise<void> {
  return invoke<void>("cmd_print_close");
}

/** Asks before losing unsaved changes. True means go on. */
export async function askDiscardChanges(): Promise<boolean> {
  const message = "Ci sono modifiche non salvate. Se continui andranno perse.";
  if (!isTauriRuntime()) return window.confirm(message);
  return ask(message, {
    title: "Diamond ShiftDeck",
    kind: "warning",
    okLabel: "Scarta modifiche",
    cancelLabel: "Torna al PDF",
  });
}

/** Last check registered with `onWindowClose`. Also asked before installing an update. */
let canLeave = async () => true;

/** Asks `canClose` before the window closes. Returns the function that stops listening. */
export function onWindowClose(canClose: () => Promise<boolean>): () => void {
  canLeave = canClose;
  if (!isTauriRuntime()) return () => {};
  const unlisten = getCurrentWindow().onCloseRequested(async (event) => {
    if (!(await canClose())) event.preventDefault();
  });
  return () => void unlisten.then((stop) => stop());
}

/** Reads type, size and warnings of the files to convert. */
export async function inspectMediaBatch(
  paths: string[],
  fps = 10
): Promise<MediaFileEntry[]> {
  return invoke<MediaFileEntry[]>("cmd_inspect_media_files", { paths, fps });
}

/** Converts all the files and returns what happened to each. */
export async function runBatchConvert(
  payload: BatchConvertPayload
): Promise<BatchSummary> {
  return invoke<BatchSummary>("cmd_run_batch_convert", { payload });
}

/** Stops the running conversion. */
export async function cancelBatchConvert(): Promise<void> {
  return invoke<void>("cmd_cancel_batch_convert");
}

/** Signatures saved on this PC. */
export async function listSignatures(): Promise<SavedSignature[]> {
  if (!isTauriRuntime()) return [];
  return invoke<SavedSignature[]>("cmd_list_signatures");
}

/** Saves a signature on this PC. */
export async function saveSignature(
  label: string,
  strokes: AnnotationPoint[][]
): Promise<SavedSignature> {
  return invoke<SavedSignature>("cmd_save_signature", { label, strokes });
}

/** Deletes a saved signature. */
export async function deleteSignature(id: string): Promise<void> {
  return invoke<void>("cmd_delete_signature", { id });
}

/** Which File Explorer menus are on. */
export async function getContextMenuStatus(): Promise<ContextMenuStatus> {
  if (!isTauriRuntime()) {
    return { registered: false, win11_modern_registered: false, win11_modern_available: false };
  }
  return invoke<ContextMenuStatus>("cmd_context_menu_status");
}

/** Turns the classic right-click menu on or off. */
export async function setContextMenuEnabled(
  enabled: boolean
): Promise<ContextMenuStatus> {
  return invoke<ContextMenuStatus>("cmd_set_context_menu", { enabled });
}

/** Turns the Windows 11 menu on or off. */
export async function setWin11ModernMenuEnabled(
  enabled: boolean
): Promise<ContextMenuStatus> {
  return invoke<ContextMenuStatus>("cmd_set_win11_modern_menu", { enabled });
}

export interface Release {
  version: string;
  date: string;
  changes: string[];
}

export interface UpdateStatus {
  available: boolean;
  latest: string;
  changelog: Release[];
}

/** Reads version.json from the latest GitHub release. */
export async function checkUpdates(): Promise<UpdateStatus> {
  return invoke<UpdateStatus>("cmd_check_updates");
}

/** Downloads and verifies the new version, reporting the percentage. */
export async function downloadUpdate(onPercent: (percent: number) => void): Promise<void> {
  const unlisten = await listen<number>("shiftdeck://update-progress", (e) => onPercent(e.payload));
  try {
    await invoke<void>("cmd_download_update");
  } finally {
    unlisten();
  }
}

/**
 * Installs the downloaded version: the app closes and the new one opens.
 * Returns false when the user prefers to keep working on an unsaved PDF.
 */
export async function installUpdate(): Promise<boolean> {
  if (!(await canLeave())) return false;
  await invoke<void>("cmd_install_update");
  return true;
}

/** Opens the GitHub page of the project in the browser. */
export async function openSourcePage(): Promise<void> {
  return invoke<void>("cmd_open_source_page");
}

/** Opens the folder with the full license texts. */
export async function openLicenses(): Promise<void> {
  return invoke<void>("cmd_open_licenses");
}

/** Shows a file or folder in File Explorer. */
export async function openOutputFolder(path: string): Promise<void> {
  return invoke<void>("cmd_reveal_in_explorer", { path });
}

/** Reports the progress of the conversion. Returns the function that stops listening. */
export async function listenBatchProgress(
  cb: (p: BatchProgress) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<BatchProgress>("shiftdeck://batch-progress", (e) =>
    cb(e.payload)
  );
}

/** Receives the files opened from File Explorer while the app is already running. */
export async function listenIncomingPaths(
  cb: (payload: { mode: string; paths: string[] }) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<{ mode: string; paths: string[] }>(
    "shiftdeck://incoming-paths",
    (e) => cb(e.payload)
  );
}

/** 1536 -> "1.5 KB" */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(2)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

/** File name without its folder. */
export function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

/** Folder of a file. */
export function parentDir(path: string): string {
  const idx = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return idx > 0 ? path.slice(0, idx) : ".";
}
