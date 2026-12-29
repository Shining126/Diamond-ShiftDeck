import React, { useRef, useState } from "react";
import { PenTool, Trash2, X } from "lucide-react";
import type { AnnotationPoint, SavedSignature } from "../lib/tauri";

interface SignatureModalProps {
  open: boolean;
  signatures: SavedSignature[];
  onClose: () => void;
  onSaveNew: (label: string, strokes: AnnotationPoint[][]) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
  onSelect: (sig: SavedSignature) => void;
}

/** Dialog to draw, save, pick and delete signatures. */
export const SignatureModal: React.FC<SignatureModalProps> = ({
  open,
  signatures,
  onClose,
  onSaveNew,
  onDelete,
  onSelect,
}) => {
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [strokes, setStrokes] = useState<AnnotationPoint[][]>([]);
  // The ref always holds the latest points, even those not rendered yet.
  const strokeRef = useRef<AnnotationPoint[] | null>(null);
  const [activeStroke, setRenderedStroke] = useState<AnnotationPoint[] | null>(null);
  /** Updates both the live points and the ones on screen. */
  const setActiveStroke = (points: AnnotationPoint[] | null) => {
    strokeRef.current = points;
    setRenderedStroke(points);
  };
  const [label, setLabel] = useState("");
  const [saving, setSaving] = useState(false);

  if (!open) return null;

  /** Converts the pointer position to 0..1 coordinates of the drawing area. */
  const getPoint = (e: React.PointerEvent<SVGSVGElement>): AnnotationPoint => {
    const rect = svgRef.current!.getBoundingClientRect();
    return {
      x: Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width)),
      y: Math.max(0, Math.min(1, (e.clientY - rect.top) / rect.height)),
    };
  };

  /** Starts a new stroke. */
  const handlePointerDown = (e: React.PointerEvent<SVGSVGElement>) => {
    e.currentTarget.setPointerCapture(e.pointerId);
    setActiveStroke([getPoint(e)]);
  };

  /** Extends the stroke being drawn. */
  const handlePointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
    if (strokeRef.current) setActiveStroke([...strokeRef.current, getPoint(e)]);
  };

  /** Ends the stroke. A single point is not a stroke and is discarded. */
  const handlePointerUp = () => {
    const stroke = strokeRef.current;
    if (stroke && stroke.length > 1) setStrokes((prev) => [...prev, stroke]);
    setActiveStroke(null);
  };

  /** Saves the drawing among the reusable signatures. */
  const handleSave = async () => {
    if (strokes.length === 0) return;
    setSaving(true);
    try {
      await onSaveNew(label || `Firma ${signatures.length + 1}`, strokes);
      setStrokes([]);
      setLabel("");
    } finally {
      setSaving(false);
    }
  };

  const toPath = (pts: AnnotationPoint[]) =>
    pts
      .map((p, i) => `${i === 0 ? "M" : "L"} ${(p.x * 400).toFixed(1)} ${(p.y * 140).toFixed(1)}`)
      .join(" ");

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="dialog-card" onClick={(e) => e.stopPropagation()} style={{ maxWidth: 520 }}>
        <div style={{ display: "flex", alignItems: "flex-start", justifyContent: "space-between", gap: 12 }}>
          <div>
            <h2 className="sheet-title">Disegna o scegli una firma</h2>
          </div>
          <button type="button" className="btn-icon" onClick={onClose} aria-label="Chiudi">
            <X size={18} strokeWidth={1.75} />
          </button>
        </div>

        <p className="row-sub" style={{ marginTop: 8, marginBottom: 14 }}>
          Resta salvata solo sul tuo PC.
        </p>

        <div
          style={{
            background: "var(--pill)",
            borderRadius: "var(--r-field)",
            padding: 10,
            border: "0.8px solid var(--hairline)",
          }}
        >
          <svg
            ref={svgRef}
            viewBox="0 0 400 140"
            style={{
              width: "100%",
              aspectRatio: "400 / 140",
              touchAction: "none",
              cursor: "crosshair",
              display: "block",
            }}
            onPointerDown={handlePointerDown}
            onPointerMove={handlePointerMove}
            onPointerUp={handlePointerUp}
          >
            <line
              x1="20"
              y1="112"
              x2="380"
              y2="112"
              stroke="var(--hairline)"
              strokeDasharray="4 4"
            />
            {strokes.map((st, idx) => (
              <path
                key={idx}
                d={toPath(st)}
                fill="none"
                stroke="var(--ink)"
                strokeWidth="2.6"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            ))}
            {activeStroke && (
              <path
                d={toPath(activeStroke)}
                fill="none"
                stroke="var(--ink)"
                strokeWidth="2.6"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            )}
          </svg>
        </div>

        <div style={{ display: "flex", gap: 8, marginTop: 12, alignItems: "center" }}>
          <input
            className="field"
            placeholder="Nome firma (es. Firma breve)"
            value={label}
            onChange={(e) => setLabel(e.target.value)}
            style={{ padding: "10px 14px" }}
          />
          <button
            type="button"
            className="btn-secondary"
            onClick={() => setStrokes([])}
            disabled={strokes.length === 0}
          >
            Pulisci
          </button>
          <button
            type="button"
            className="btn-pill filled"
            onClick={handleSave}
            disabled={strokes.length === 0 || saving}
            style={{ minHeight: 44, padding: "0 18px" }}
          >
            Salva
          </button>
        </div>

        {signatures.length > 0 && (
          <div style={{ marginTop: 18 }}>
            <div className="row-sub" style={{ marginBottom: 8 }}>
              Firme salvate
            </div>
            <div className="card grouped" style={{ boxShadow: "none" }}>
              {signatures.map((sig) => (
                <div key={sig.id} className="list-row" style={{ padding: "10px 14px" }}>
                  <div className="row-icon">
                    <PenTool size={16} strokeWidth={1.75} />
                  </div>
                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div className="row-title">{sig.label}</div>
                    <svg viewBox="0 0 400 140" style={{ width: 110, height: 34, display: "block" }}>
                      {sig.strokes.map((st, idx) => (
                        <path
                          key={idx}
                          d={toPath(st)}
                          fill="none"
                          stroke="var(--ink)"
                          strokeWidth="4"
                          strokeLinecap="round"
                          strokeLinejoin="round"
                        />
                      ))}
                    </svg>
                  </div>
                  <button
                    type="button"
                    className="btn-pill filled"
                    onClick={() => {
                      onSelect(sig);
                      onClose();
                    }}
                  >
                    Inserisci
                  </button>
                  <button
                    type="button"
                    className="btn-icon"
                    onClick={() => onDelete(sig.id)}
                    aria-label="Elimina firma"
                    style={{ color: "var(--negative)" }}
                  >
                    <Trash2 size={16} strokeWidth={1.75} />
                  </button>
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  );
};
