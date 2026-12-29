/**
 * Local batch converter view for PDFs, images, and videos:
 * - Supports user-selected PDF page ranges (single extracted PDF vs individual page PDFs).
 * - Displays video safety warnings (>15s or >200 frames) with suggested FPS,
 *   live progress, and cooperative cancellation (terminating FFmpeg Job Objects cleanly).
 */
import React, { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  FileImage,
  FileText,
  Film,
  FolderOpen,
  FolderOutput,
  Plus,
  Trash2,
  X,
} from "lucide-react";
import { ShiftDeckLogo } from "../components/ShiftDeckLogo";
import {
  cancelBatchConvert,
  formatBytes,
  inspectMediaBatch,
  listenBatchProgress,
  openMediaFilesDialog,
  openOutputFolder,
  parentDir,
  pickOutputFolderDialog,
  runBatchConvert,
  type BatchProgress,
  type BatchSummary,
  type BatchTargetFormat,
  type MediaFileEntry,
  type Notify,
} from "../lib/tauri";

interface QuickConvertViewProps {
  paths: string[];
  /** A new object selects that format, even if it was already requested before. */
  targetRequest?: { target: BatchTargetFormat } | null;
  compactMode?: boolean;
  onUpdatePaths: (next: string[]) => void;
  onNotify: Notify;
}

const TARGET_CHIPS: { id: BatchTargetFormat; label: string; group: "pdf" | "image" | "video" }[] = [
  { id: "single_pdf", label: "PDF unico", group: "pdf" },
  { id: "separate_pdfs", label: "PDF separati", group: "pdf" },
  { id: "png", label: "PNG", group: "image" },
  { id: "jpg", label: "JPG", group: "image" },
  { id: "webp", label: "WEBP", group: "image" },
  { id: "gif", label: "GIF", group: "video" },
  { id: "png_frames", label: "Frame PNG", group: "video" },
  { id: "jpg_frames", label: "Frame JPG", group: "video" },
];

const Slider: React.FC<{
  label: string;
  display: string;
  min: number;
  max: number;
  step: number;
  value: number;
  onChange: (value: number) => void;
}> = ({ label, display, onChange, ...range }) => (
  <label style={{ display: "block" }}>
    <span className="split-row" style={{ marginBottom: 8 }}>
      <span className="row-sub">{label}</span>
      <span className="row-title tabular">{display}</span>
    </span>
    <input
      type="range"
      className="shift-slider"
      {...range}
      onChange={(e) => onChange(Number(e.target.value))}
    />
  </label>
);

/** Converter: list of files, output options and progress. */
export const QuickConvertView: React.FC<QuickConvertViewProps> = ({
  paths,
  targetRequest = null,
  compactMode = false,
  onUpdatePaths,
  onNotify,
}) => {
  const [entries, setEntries] = useState<MediaFileEntry[]>([]);
  const [target, setTarget] = useState<BatchTargetFormat>("single_pdf");

  useEffect(() => {
    if (targetRequest) setTarget(targetRequest.target);
  }, [targetRequest]);
  const [quality, setQuality] = useState(90);
  const [dpi, setDpi] = useState(150);
  const [fps, setFps] = useState(10);
  const [pageRange, setPageRange] = useState("");
  const [extractAsSinglePdf, setExtractAsSinglePdf] = useState(true);
  const [optimizePng, setOptimizePng] = useState(false);
  const [outputDir, setOutputDir] = useState("");
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<BatchProgress | null>(null);
  const [summary, setSummary] = useState<BatchSummary | null>(null);

  useEffect(() => {
    if (paths.length === 0) {
      setEntries([]);
      return;
    }
    let cancelled = false;
    void inspectMediaBatch(paths, fps).then((list) => {
      if (cancelled) return;
      setEntries(list);
      if (!outputDir && list.length > 0) {
        setOutputDir(parentDir(list[0].path));
      }
      // Smart default format based on incoming file types.
      const hasVideo = list.some((i) => i.kind === "video");
      const allPdf = list.every((i) => i.kind === "pdf");
      if (hasVideo && !["gif", "png_frames", "jpg_frames"].includes(target)) {
        setTarget("gif");
      } else if (allPdf && list.length === 1 && target === "single_pdf") {
        setTarget("png");
      }
    });
    return () => {
      cancelled = true;
    };
  }, [paths, fps]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void listenBatchProgress((p) => setProgress(p)).then((fn) => {
      unlisten = fn;
    });
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

  const totalSizeBytes = useMemo(
    () => entries.reduce((acc, item) => acc + item.file_size_bytes, 0),
    [entries]
  );

  const allWarnings = useMemo(
    () => entries.flatMap((e) => e.warnings.map((w) => ({ file: e.name, ...w }))),
    [entries]
  );

  const hasVideo = entries.some((e) => e.kind === "video");
  const hasPdf = entries.some((e) => e.kind === "pdf");

  /** Adds files chosen by the user. */
  const handleAddFiles = async () => {
    const picked = await openMediaFilesDialog();
    if (picked.length === 0) return;
    const merged = Array.from(new Set([...paths, ...picked]));
    onUpdatePaths(merged);
    setSummary(null);
  };

  /** Removes a file from the list, not from the disk. */
  const handleRemove = (path: string) => {
    onUpdatePaths(paths.filter((p) => p !== path));
  };

  /** Changes the output folder. */
  const handlePickOutput = async () => {
    const dir = await pickOutputFolderDialog();
    if (dir) setOutputDir(dir);
  };

  /** Converts the list with the chosen options. */
  const handleConvert = async () => {
    if (paths.length === 0) return;
    const resolvedOut = outputDir || parentDir(paths[0]);
    setRunning(true);
    setSummary(null);
    setProgress({
      completed: 0,
      total: paths.length,
      current_file: "",
      succeeded: 0,
      failed: 0,
    });

    try {
      const res = await runBatchConvert({
        inputs: paths,
        output_dir: resolvedOut,
        target,
        quality,
        dpi,
        fps,
        max_width: target === "gif" ? 720 : null,
        page_range: pageRange.trim() || null,
        extract_as_single_pdf: extractAsSinglePdf,
        optimize_png: optimizePng,
        overwrite: false,
      });
      setSummary(res);
      if (res.cancelled) {
        onNotify("Conversione annullata, file temporanei rimossi", "info");
      } else if (res.failed === 0) {
        onNotify(`Conversione completata: ${res.outputs.length} file creati`, "positive");
      } else {
        onNotify(
          `Completata con ${res.failed} errori su ${res.total} file`,
          "negative"
        );
      }
    } catch (err) {
      onNotify(`Errore conversione: ${String(err)}`, "negative");
    } finally {
      setRunning(false);
    }
  };

  /** Asks the running conversion to stop. */
  const handleCancel = async () => {
    await cancelBatchConvert();
    onNotify("Interruzione in corso…", "info");
  };

  const pct =
    progress && progress.total > 0
      ? Math.round((progress.completed / progress.total) * 100)
      : 0;

  return (
    <div className={`page-scroll${compactMode ? " compact" : ""}`}>
      <div className="page-column">
        <div className="split-row" style={{ marginBottom: 18 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
            <ShiftDeckLogo size={36} />
            <h1 className="page-title" style={{ margin: 0, fontSize: compactMode ? 24 : 30 }}>
              Converti file
            </h1>
          </div>
          {entries.length > 0 && (
            <button type="button" className="btn-pill" onClick={handleAddFiles}>
              <Plus size={15} strokeWidth={1.75} />
              Aggiungi
            </button>
          )}
        </div>

        {/* Selected Files List */}
        {entries.length === 0 ? (
          <div className="card soft" style={{ padding: 24, marginBottom: 16 }}>
            <p className="lead">Scegli PDF, immagini o video da convertire sul tuo PC.</p>
            <button type="button" className="btn-secondary" onClick={handleAddFiles}>
              <FolderOpen size={16} strokeWidth={1.75} />
              Scegli file
            </button>
          </div>
        ) : (
          <div style={{ marginBottom: 18 }}>
            <div className="split-row" style={{ padding: "0 4px 8px" }}>
              <span className="row-sub tabular">
                {entries.length} file · {formatBytes(totalSizeBytes)}
              </span>
              <button
                type="button"
                className="btn-text danger"
                style={{ padding: "4px 8px", fontSize: 12.5 }}
                onClick={() => {
                  onUpdatePaths([]);
                  setSummary(null);
                }}
              >
                Svuota elenco
              </button>
            </div>

            <div className="card grouped">
              {entries.map((item) => {
                const Icon =
                  item.kind === "pdf"
                    ? FileText
                    : item.kind === "video"
                      ? Film
                      : FileImage;
                return (
                  <div key={item.path} className="list-row">
                    <div className="row-icon">
                      <Icon size={18} strokeWidth={1.75} />
                    </div>
                    <div style={{ flex: 1, minWidth: 0 }}>
                      <div className="row-title truncate" title={item.path}>
                        {item.name}
                      </div>
                      <div className="row-sub tabular">
                        {item.detail} · {formatBytes(item.file_size_bytes)}
                      </div>
                    </div>
                    <button
                      type="button"
                      className="btn-icon"
                      style={{ width: 32, height: 32 }}
                      onClick={() => handleRemove(item.path)}
                      aria-label={`Rimuovi ${item.name}`}
                    >
                      <Trash2 size={15} strokeWidth={1.75} />
                    </button>
                  </div>
                );
              })}
            </div>
          </div>
        )}

        {/* Long videos: suggest a lower frame rate */}
        {allWarnings.length > 0 && (
          <div
            className="card warning"
          >
            <div className="row-icon highlight">
              <AlertTriangle size={17} strokeWidth={1.8} />
            </div>
            <div style={{ flex: 1, minWidth: 0 }}>
              <div className="row-title" style={{ fontSize: 13.5 }}>
                Video lungo rilevato
              </div>
              <div className="row-sub">{allWarnings[0].message}</div>
            </div>
            <button
              type="button"
              className="btn-pill"
              onClick={() => setFps(allWarnings[0].suggested_fps)}
            >
              Usa {allWarnings[0].suggested_fps} fps
            </button>
          </div>
        )}

        {/* Target format and the one option that matters for it */}
        <div className="card" style={{ marginBottom: 16 }}>
          <div className="row-sub" style={{ marginBottom: 10 }}>
            Converti in
          </div>
          <div style={{ display: "flex", flexWrap: "wrap", gap: 8, marginBottom: 18 }}>
            {TARGET_CHIPS.map((chip) => {
              const active = target === chip.id;
              const label =
                chip.id === "separate_pdfs" && hasPdf
                  ? "Estrai / Dividi PDF"
                  : chip.label;
              return (
                <button
                  key={chip.id}
                  type="button"
                  className={`btn-pill${active ? " active" : ""}`}
                  onClick={() => setTarget(chip.id)}
                >
                  {label}
                </button>
              );
            })}
          </div>

          {hasVideo || target === "gif" || target === "png_frames" || target === "jpg_frames" ? (
            <Slider
              label="Fotogrammi al secondo"
              display={`${fps} fps`}
              min={1}
              max={24}
              step={1}
              value={fps}
              onChange={setFps}
            />
          ) : hasPdf && target === "separate_pdfs" ? (
            <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
              <div>
                <div className="row-sub" style={{ marginBottom: 6 }}>
                  Pagine da estrarre
                </div>
                <input
                  className="field"
                  placeholder="Tutte, oppure ad esempio 1, 3-4"
                  value={pageRange}
                  onChange={(e) => setPageRange(e.target.value)}
                />
              </div>

              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
                {[
                  { single: true, label: "Un solo PDF" },
                  { single: false, label: "Un PDF per pagina" },
                ].map(({ single, label }) => (
                  <button
                    key={label}
                    type="button"
                    className={`choice-tile${extractAsSinglePdf === single ? " active" : ""}`}
                    aria-pressed={extractAsSinglePdf === single}
                    onClick={() => setExtractAsSinglePdf(single)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
          ) : hasPdf && target === "single_pdf" ? (
            <div className="row-sub">
              Unisce tutti i file in un unico PDF.
            </div>
          ) : hasPdf && (target === "png" || target === "jpg" || target === "webp") ? (
            <Slider
              label="Risoluzione"
              display={`${dpi} DPI`}
              min={72}
              max={300}
              step={12}
              value={dpi}
              onChange={setDpi}
            />
          ) : (
            <Slider
              label="Qualità"
              display={`${quality}%`}
              min={50}
              max={100}
              step={5}
              value={quality}
              onChange={setQuality}
            />
          )}

          {target === "png" && !hasVideo && (
            <label className="check-label" style={{ marginTop: 14 }}>
              <input
                type="checkbox"
                checked={optimizePng}
                onChange={(e) => setOptimizePng(e.target.checked)}
              />
              Riduci il peso senza perdere qualità
            </label>
          )}

          {/* Output directory row */}
          <div className="split-row card-footer">
            <div style={{ minWidth: 0 }}>
              <div className="row-sub">Salva in</div>
              <div className="row-title truncate" title={outputDir}>
                {outputDir || "Stessa cartella dei file"}
              </div>
            </div>
            <button type="button" className="btn-secondary" onClick={handlePickOutput}>
              <FolderOutput size={15} strokeWidth={1.75} />
              Cambia
            </button>
          </div>
        </div>

        {/* Live Progress */}
        {running && progress && (
          <div className="card" style={{ marginBottom: 16 }}>
            <div className="split-row" style={{ marginBottom: 8 }}>
              <span className="row-sub tabular">
                {progress.completed} di {progress.total} file
              </span>
              <button type="button" className="btn-text danger" onClick={handleCancel}>
                <X size={14} strokeWidth={1.75} /> Annulla
              </button>
            </div>
            <div className="progress-track">
              <div className="progress-fill" style={{ width: `${Math.max(8, pct)}%` }} />
            </div>
          </div>
        )}

        {/* Completion Summary */}
        {summary && !running && (
          <div className="card" style={{ marginBottom: 16 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
              <div className={`row-icon ${summary.failed === 0 ? "positive" : "negative"}`}>
                <CheckCircle2 size={18} strokeWidth={1.75} />
              </div>
              <div style={{ flex: 1, minWidth: 0 }}>
                <div className="row-title">
                  {summary.cancelled
                    ? "Conversione annullata"
                    : `${summary.outputs.length} file creati`}
                </div>
                {summary.failed > 0 && (
                  <div className="row-sub tabular">{summary.failed} non riusciti</div>
                )}
              </div>
              {summary.outputs.length > 0 && (
                <button
                  type="button"
                  className="btn-secondary"
                  onClick={() => openOutputFolder(summary.outputs[0])}
                >
                  Apri cartella
                </button>
              )}
            </div>
            {summary.items.some((i) => i.error) && (
              <div
                style={{
                  marginTop: 12,
                  paddingTop: 10,
                  borderTop: "0.8px solid var(--hairline)",
                  display: "flex",
                  flexDirection: "column",
                  gap: 4,
                }}
              >
                {summary.items
                  .filter((i) => i.error)
                  .map((i, idx) => (
                    <div key={idx} className="row-sub" style={{ color: "var(--negative)" }}>
                      {i.error}
                    </div>
                  ))}
              </div>
            )}
          </div>
        )}

        <button
          type="button"
          className="btn-primary"
          disabled={entries.length === 0 || running}
          onClick={handleConvert}
        >
          {running ? "Conversione in corso…" : "Converti ora"}
        </button>
      </div>
    </div>
  );
};
