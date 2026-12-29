/**
 * PDF viewer. Page and annotation edits stay in memory (see viewer/editorState) and reach the
 * file only through "Salva", so the original is never changed behind the user's back.
 */
import React, { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, FolderOpen } from "lucide-react";
import { ShiftDeckLogo } from "../components/ShiftDeckLogo";
import { SignatureModal } from "../components/SignatureModal";
import {
  askDiscardChanges,
  baseName,
  deleteSignature,
  listSignatures,
  loadPicture,
  onWindowClose,
  openPdfDialog,
  openPictureDialog,
  pdfApplyEdits,
  pdfOpen,
  savePdfAsDialog,
  saveSignature,
  type AnnotationPoint,
  type Notify,
  type PdfDocumentInfo,
  type SavedSignature,
} from "../lib/tauri";
import { AnnotationLayer } from "./viewer/AnnotationLayer";
import { AnnotationBar, HIGHLIGHT_COLOR, INK_COLOR } from "./viewer/AnnotationBar";
import {
  deleteGroup,
  deletePage,
  displayedSize,
  editorReducer,
  EMPTY_HISTORY,
  insertBlankPage,
  movePage,
  rotatePage,
  toPdfEdits,
  updateAnnotations,
  type Snapshot,
  type Tool,
} from "./viewer/editorState";
import { PageImage } from "./viewer/PageImage";
import { PageRail } from "./viewer/PageRail";
import { usePageImage, useThumbnails } from "./viewer/usePageImages";
import { printPdf } from "./viewer/printPdf";
import { ViewerToolbar } from "./viewer/ViewerToolbar";

/** Screen pixels per PDF point at 100% zoom. */
const PX_PER_PT = 96 / 72;
const clampZoom = (zoom: number) => Math.max(40, Math.min(300, zoom));

interface ViewerViewProps {
  /** False while another tab is shown; the view stays mounted so no work is lost. */
  active: boolean;
  /** A new object asks to open that file, even if the path is the same as before. */
  openRequest: { path: string } | null;
  onNotify: Notify;
  onSendToConvert: (paths: string[]) => void;
}

/** PDF viewer and editor. Every change stays in memory until it is saved. */
export const ViewerView: React.FC<ViewerViewProps> = ({
  active,
  openRequest,
  onNotify,
  onSendToConvert,
}) => {
  const [doc, setDoc] = useState<PdfDocumentInfo | null>(null);
  const [history, dispatch] = useReducer(editorReducer, EMPTY_HISTORY);
  const { pages, annotations } = history.present;
  const dirty = history.present !== history.saved;

  const [selectedIndex, setSelectedIndex] = useState(0);
  const pageIndex = Math.max(0, Math.min(selectedIndex, pages.length - 1));
  const page = pages[pageIndex];

  const [zoom, setZoom] = useState(100);
  const [railOpen, setRailOpen] = useState(true);
  const [saving, setSaving] = useState(false);
  const [printing, setPrinting] = useState(false);
  const nextPageKey = useRef(-1);

  const [annotating, setAnnotating] = useState(false);
  const [tool, setTool] = useState<Tool>("highlight");
  const [color, setColor] = useState(HIGHLIGHT_COLOR);
  const [flatten, setFlatten] = useState(false);
  // Outside annotation mode a click still selects, so what was placed can always be adjusted.
  const activeTool: Tool = annotating ? tool : "select";
  const [selected, setSelected] = useState<string | null>(null);
  const selection =
    activeTool === "select" &&
    annotations.some((a) => a.group === selected && a.pageKey === page?.key)
      ? selected
      : null;

  const [signaturesOpen, setSignaturesOpen] = useState(false);
  const [signatures, setSignatures] = useState<SavedSignature[]>([]);
  const [pendingSignature, setPendingSignature] = useState<SavedSignature | null>(null);

  const reportRenderError = useCallback(
    (err: unknown) => onNotify(`Impossibile mostrare la pagina: ${String(err)}`, "negative"),
    [onNotify]
  );
  const pageUrl = usePageImage(doc, page?.source ?? null, zoom, reportRenderError);
  const { thumbnails, requestThumbnail } = useThumbnails(doc);

  /** Reads the PDF and starts a new history. */
  const loadDocument = async (path: string) => {
    const info = await pdfOpen(path);
    setDoc(info);
    dispatch({ type: "load", doc: info });
  };

  /** Opens a PDF, asking first if there are unsaved changes. */
  const openDocument = async (path: string) => {
    if (saving) return;
    if (dirty && (path === doc?.path || !(await askDiscardChanges()))) return;
    try {
      await loadDocument(path);
      setSelectedIndex(0);
    } catch (err) {
      onNotify(`Impossibile aprire il PDF: ${String(err)}`, "negative");
    }
  };

  /** Lets the user choose the PDF to open. */
  const pickDocument = async () => {
    const path = await openPdfDialog();
    if (path) await openDocument(path);
  };

  // Edits made while a save is running would be lost when the saved file is reloaded.
  const edit = (change: (current: Snapshot) => Snapshot) => {
    if (!saving) dispatch({ type: "edit", edit: change });
  };
  const undo = () => !saving && dispatch({ type: "undo" });
  const redo = () => !saving && dispatch({ type: "redo" });

  /** Moves a page and keeps it selected. */
  const handleMove = (from: number, to: number) => {
    edit((s) => movePage(s, from, to));
    setSelectedIndex(to);
  };

  /** Deletes a page. */
  const handleDelete = (index: number) => {
    const { key } = pages[index];
    edit((s) => deletePage(s, key));
    if (index < pageIndex) setSelectedIndex(pageIndex - 1);
  };

  /** Adds an empty page at the given position. */
  const handleInsertBlank = (index: number) => {
    const key = nextPageKey.current--;
    edit((s) => insertBlankPage(s, index, key));
    setSelectedIndex(index);
  };

  const deleteSelection = () => selection && edit((s) => deleteGroup(s, selection));

  /** Places a picture chosen by the user on the current page. */
  const handleAddPicture = async () => {
    const path = await openPictureDialog();
    if (!path) return;
    try {
      const picture = await loadPicture(path);
      const paper = displayedSize(page);
      // Centred, at most 40% of the page wide and 50% tall.
      const ratio = (picture.height / picture.width) * (paper.width / paper.height);
      const width = Math.min(0.4, 0.5 / ratio);
      const height = width * ratio;
      const id = crypto.randomUUID();
      edit((s) => ({
        ...s,
        annotations: [
          ...s.annotations,
          {
            id,
            group: id,
            pageKey: page.key,
            kind: "image",
            color: INK_COLOR,
            opacity: 1,
            stroke_width: 0,
            rotation: 0,
            image: picture.data_url,
            points: [
              { x: 0.5 - width / 2, y: 0.5 - height / 2 },
              { x: 0.5 + width / 2, y: 0.5 + height / 2 },
            ],
          },
        ],
      }));
      setTool("select");
      setSelected(id);
    } catch (err) {
      onNotify(`Immagine non aggiunta: ${String(err)}`, "negative");
    }
  };

  /** Prints the document as it is now, unsaved changes included. */
  const print = async () => {
    if (!doc || printing) return;
    setPrinting(true);
    try {
      await printPdf(
        doc.path,
        toPdfEdits(pages, annotations, flatten),
        pages.map(displayedSize),
        (current, total) => onNotify(`Preparo la stampa: pagina ${current} di ${total}`)
      );
    } catch (err) {
      onNotify(`Stampa non riuscita: ${String(err)}`, "negative");
    } finally {
      setPrinting(false);
    }
  };

  const suggestedName = (suffix: string) => doc!.path.replace(/(\.pdf)?$/i, `${suffix}.pdf`);

  /** Saves one page as a new PDF. */
  const handleExtract = async (index: number) => {
    if (!doc) return;
    const target = await savePdfAsDialog(suggestedName(`_pag_${index + 1}`));
    if (!target) return;
    if (target.toLowerCase() === doc.path.toLowerCase()) {
      onNotify("Scegli un nome diverso dal PDF aperto", "negative");
      return;
    }
    try {
      await pdfApplyEdits(doc.path, target, toPdfEdits([pages[index]], annotations, false));
      onNotify(`Pagina ${index + 1} salvata in ${baseName(target)}`, "positive");
    } catch (err) {
      onNotify(`Estrazione non riuscita: ${String(err)}`, "negative");
    }
  };

  /** Writes the changes to the original file, or to a copy. */
  const save = async (asCopy: boolean) => {
    if (!doc || saving || (!asCopy && !dirty)) return;
    setSaving(true);
    try {
      const target = asCopy ? await savePdfAsDialog(suggestedName("_copia")) : doc.path;
      if (!target) return;
      const saved = await pdfApplyEdits(doc.path, target, toPdfEdits(pages, annotations, flatten));
      setSelectedIndex(pageIndex);
      await loadDocument(saved);
      onNotify(asCopy ? `Copia salvata in ${baseName(saved)}` : "PDF salvato", "positive");
    } catch (err) {
      onNotify(`Salvataggio non riuscito: ${String(err)}`, "negative");
    } finally {
      setSaving(false);
    }
  };

  /** Sets the color of the next annotation and of the selected one. */
  const selectColor = (hex: string) => {
    setColor(hex);
    if (!selection) return;
    edit((s) => ({
      ...s,
      annotations: s.annotations.map((a) => (a.group === selection ? { ...a, color: hex } : a)),
    }));
  };

  /** Changes the active tool. */
  const selectTool = (next: Tool) => {
    if (next === "signature") {
      setSignaturesOpen(true);
      return;
    }
    setTool(next);
    if (next === "select") return;
    if (next === "highlight") setColor(HIGHLIGHT_COLOR);
    else if (color === HIGHLIGHT_COLOR) setColor(INK_COLOR);
  };

  /** The next click on the page places this signature. */
  const applySignature = (signature: SavedSignature) => {
    setPendingSignature(signature);
    setTool("signature");
    if (color === HIGHLIGHT_COLOR) setColor(INK_COLOR);
    onNotify("Fai clic sulla pagina per inserire la firma");
  };

  /** Saves a new signature. */
  const handleSaveSignature = async (label: string, strokes: AnnotationPoint[][]) => {
    try {
      const saved = await saveSignature(label, strokes);
      setSignatures((prev) => [...prev, saved]);
      setPendingSignature(saved);
      setTool("signature");
      onNotify("Firma salvata sul PC", "positive");
    } catch (err) {
      onNotify(`Firma non salvata: ${String(err)}`, "negative");
      throw err;
    }
  };

  /** Deletes a saved signature. */
  const handleDeleteSignature = async (id: string) => {
    await deleteSignature(id);
    setSignatures((prev) => prev.filter((s) => s.id !== id));
  };

  useEffect(() => {
    void listSignatures().then(setSignatures).catch(() => {});
  }, []);

  useEffect(() => {
    if (openRequest) void openDocument(openRequest.path);
    // Runs once per request, not whenever the handler changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openRequest]);

  // Listeners are registered once and always see the latest render through this ref.
  const latest = useRef({ dirty, undo, redo, save, pickDocument, print, deleteSelection });
  latest.current = { dirty, undo, redo, save, pickDocument, print, deleteSelection };

  useEffect(() => onWindowClose(async () => !latest.current.dirty || (await askDiscardChanges())), []);

  useEffect(() => {
    if (!active) return;
    // Non-passive, otherwise WebView2 applies its own zoom to the whole window.
    const handleWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      const step = Math.abs(e.deltaY) < 40 ? 8 : 15;
      setZoom((z) => clampZoom(z + (e.deltaY < 0 ? step : -step)));
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLInputElement && e.target.type === "text";
      const { undo, redo, save, pickDocument, print, deleteSelection } = latest.current;
      if (!e.ctrlKey && !e.metaKey) {
        if (typing) return;
        if (e.key === "Delete" || e.key === "Backspace") deleteSelection();
        else if (e.key === "Escape") setSelected(null);
        return;
      }
      const key = e.key.toLowerCase();
      if (key === "+" || key === "=") setZoom((z) => clampZoom(z + 20));
      else if (key === "-") setZoom((z) => clampZoom(z - 20));
      else if (key === "0") setZoom(100);
      else if (key === "z" && !typing) e.shiftKey ? redo() : undo();
      else if (key === "y" && !typing) redo();
      else if (key === "s") void save(false);
      else if (key === "p") void print();
      else if (key === "o") void pickDocument();
      else return;
      e.preventDefault();
    };
    window.addEventListener("wheel", handleWheel, { passive: false });
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("wheel", handleWheel);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [active]);

  if (!doc || !page) {
    return (
      <div className="page-scroll">
        <div className="page-column">
          <ShiftDeckLogo size={36} />
          <h1 className="page-title" style={{ margin: "18px 0" }}>
            Apri un documento
          </h1>
          <div className="card hero-card">
            <p className="lead">
              Leggi, annota e riordina le pagine di un PDF. I file restano sul tuo PC.
            </p>
            <button type="button" className="btn-primary" onClick={pickDocument}>
              <FolderOpen size={18} strokeWidth={1.9} />
              Apri un file PDF
            </button>
          </div>
        </div>
      </div>
    );
  }

  const size = displayedSize(page);
  const scale = PX_PER_PT * (zoom / 100);
  const widthPx = Math.round(size.width * scale);
  const heightPx = Math.round(size.height * scale);

  return (
    <div className="viewer">
      <ViewerToolbar
        fileName={baseName(doc.path)}
        filePath={doc.path}
        dirty={dirty}
        saving={saving}
        printing={printing}
        zoom={zoom}
        railOpen={railOpen}
        annotating={annotating}
        canUndo={history.past.length > 0}
        canRedo={history.future.length > 0}
        onToggleRail={() => setRailOpen((v) => !v)}
        onOpen={pickDocument}
        onZoomBy={(delta) => setZoom((z) => clampZoom(z + delta))}
        onZoomReset={() => setZoom(100)}
        onUndo={undo}
        onRedo={redo}
        onRotate={() => edit((s) => rotatePage(s, page.key))}
        onToggleAnnotate={() => setAnnotating((v) => !v)}
        onSave={() => save(false)}
        onSaveCopy={() => save(true)}
        onPrint={print}
        onConvert={() => {
          if (dirty) onNotify("La conversione usa l'ultima versione salvata del PDF");
          onSendToConvert([doc.path]);
        }}
      />

      <div className="viewer-body">
        {railOpen && (
          <PageRail
            pages={pages}
            currentIndex={pageIndex}
            thumbnails={thumbnails}
            onRequestThumbnail={requestThumbnail}
            onSelect={setSelectedIndex}
            onMove={handleMove}
            onExtract={handleExtract}
            onDelete={handleDelete}
            onInsertBlank={handleInsertBlank}
          />
        )}

        <div className="viewer-stage">
          {annotating && (
            <AnnotationBar
              tool={tool}
              color={color}
              flatten={flatten}
              onSelectTool={selectTool}
              hasSelection={selection !== null}
              onSelectColor={selectColor}
              onAddPicture={handleAddPicture}
              onDeleteSelection={deleteSelection}
              onFlattenChange={setFlatten}
            />
          )}

          <div className={`viewer-canvas${annotating ? " annotating" : ""}`}>
            <div className="page-surface" style={{ width: widthPx, height: heightPx }}>
              <PageImage
                page={page}
                url={page.source === null ? null : (pageUrl ?? thumbnails[page.source])}
                alt={`Pagina ${pageIndex + 1}`}
              />
              <AnnotationLayer
                key={page.key}
                pageKey={page.key}
                page={{ widthPx, heightPx, pxPerPt: scale }}
                tool={activeTool}
                color={color}
                annotations={annotations}
                pendingSignature={pendingSignature}
                selectedGroup={selection}
                onSelect={setSelected}
                onAdd={(added) =>
                  edit((s) => ({ ...s, annotations: [...s.annotations, ...added] }))
                }
                onChange={(changed) => edit((s) => updateAnnotations(s, changed))}
                onDelete={(group) => edit((s) => deleteGroup(s, group))}
                onSignaturePlaced={() => {
                  setPendingSignature(null);
                  setTool("select");
                }}
              />
            </div>

            {pages.length > 1 && (
              <div className="page-nav">
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={pageIndex === 0}
                  onClick={() => setSelectedIndex(pageIndex - 1)}
                >
                  <ChevronLeft size={16} strokeWidth={1.75} />
                  Precedente
                </button>
                <span className="row-sub tabular">
                  {pageIndex + 1} di {pages.length}
                </span>
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={pageIndex === pages.length - 1}
                  onClick={() => setSelectedIndex(pageIndex + 1)}
                >
                  Successiva
                  <ChevronRight size={16} strokeWidth={1.75} />
                </button>
              </div>
            )}
          </div>
        </div>
      </div>

      <SignatureModal
        open={signaturesOpen}
        signatures={signatures}
        onClose={() => setSignaturesOpen(false)}
        onSaveNew={handleSaveSignature}
        onDelete={handleDeleteSignature}
        onSelect={applySignature}
      />
    </div>
  );
};
