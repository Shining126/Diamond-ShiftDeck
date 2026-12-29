import React from "react";
import {
  ArrowUpRight,
  Highlighter,
  ImagePlus,
  MousePointer2,
  Pencil,
  PenTool,
  Square,
  Trash2,
  Type,
} from "lucide-react";
import type { Tool } from "./editorState";

export const HIGHLIGHT_COLOR = "#F5C518";
export const INK_COLOR = "#141414";

const TOOLS: { id: Tool; label: string; icon: React.ElementType }[] = [
  { id: "select", label: "Seleziona e sposta", icon: MousePointer2 },
  { id: "highlight", label: "Evidenzia", icon: Highlighter },
  { id: "ink", label: "Penna", icon: Pencil },
  { id: "rect", label: "Rettangolo", icon: Square },
  { id: "arrow", label: "Freccia", icon: ArrowUpRight },
  { id: "text", label: "Testo", icon: Type },
  { id: "signature", label: "Firma", icon: PenTool },
];

const COLORS = [
  { label: "Giallo", hex: HIGHLIGHT_COLOR },
  { label: "Nero", hex: INK_COLOR },
  { label: "Rosso", hex: "#DC2626" },
  { label: "Blu", hex: "#2D6390" },
  { label: "Verde", hex: "#15803D" },
];

interface AnnotationBarProps {
  tool: Tool;
  color: string;
  flatten: boolean;
  hasSelection: boolean;
  onSelectTool: (tool: Tool) => void;
  onSelectColor: (hex: string) => void;
  onAddPicture: () => void;
  onDeleteSelection: () => void;
  onFlattenChange: (flatten: boolean) => void;
}

/** Annotation tools, colors and actions on the selection. */
export const AnnotationBar: React.FC<AnnotationBarProps> = ({
  tool,
  color,
  flatten,
  hasSelection,
  onSelectTool,
  onSelectColor,
  onAddPicture,
  onDeleteSelection,
  onFlattenChange,
}) => (
  <div className="annotation-bar" role="toolbar" aria-label="Strumenti di annotazione">
    {TOOLS.map(({ id, label, icon: Icon }) => (
      <button
        key={id}
        type="button"
        className={`btn-icon compact${tool === id ? " active" : ""}`}
        title={label}
        aria-label={label}
        aria-pressed={tool === id}
        onClick={() => onSelectTool(id)}
      >
        <Icon size={16} strokeWidth={1.75} />
      </button>
    ))}
    <button
      type="button"
      className="btn-icon compact"
      title="Aggiungi un'immagine"
      aria-label="Aggiungi un'immagine"
      onClick={onAddPicture}
    >
      <ImagePlus size={16} strokeWidth={1.75} />
    </button>
    <span className="bar-divider" />
    {COLORS.map(({ hex, label }) => (
      <button
        key={hex}
        type="button"
        className={`color-dot${color === hex ? " active" : ""}`}
        title={label}
        aria-label={label}
        aria-pressed={color === hex}
        style={{ background: hex }}
        onClick={() => onSelectColor(hex)}
      />
    ))}
    <span className="bar-divider" />
    <button
      type="button"
      className="btn-icon compact"
      title="Elimina la selezione (Canc)"
      aria-label="Elimina la selezione"
      disabled={!hasSelection}
      onClick={onDeleteSelection}
    >
      <Trash2 size={16} strokeWidth={1.75} />
    </button>
    <label className="check-label" title="Le annotazioni diventano parte della pagina e non si possono più modificare">
      <input type="checkbox" checked={flatten} onChange={(e) => onFlattenChange(e.target.checked)} />
      Rendi definitive
    </label>
  </div>
);
