/** Draws the annotations of a page and handles creating, selecting, moving and resizing them. */
import React, { useCallback, useMemo, useRef, useState } from "react";
import type { AnnotationPoint, SavedSignature } from "../../lib/tauri";
import {
  boundsOf,
  DEFAULT_FONT_PT,
  moveBy,
  resizeTo,
  transformAnnotation,
  type Box,
  type PageMetrics,
  type Transform,
} from "./annotationGeometry";
import { AnnotationShape } from "./AnnotationShape";
import type { EditorAnnotation, Tool } from "./editorState";

const STROKE_WIDTH = 0.004;
/** Width of a new signature relative to the page, and height/width of the area it is drawn in. */
const SIGNATURE_WIDTH = 0.24;
const SIGNATURE_RATIO = 140 / 400;
const HIT_PADDING_PX = 5;

/**
 * State that event handlers can also read at once. Pointer movements are rendered later than
 * they happen, so on release the rendered value may still miss the last one.
 */
function useLiveState<T>(initial: T) {
  const live = useRef(initial);
  const [rendered, setRendered] = useState(initial);
  const set = useCallback((value: T) => {
    live.current = value;
    setRendered(value);
  }, []);
  return [rendered, set, live] as const;
}

interface AnnotationLayerProps {
  pageKey: number;
  page: PageMetrics;
  tool: Tool;
  color: string;
  annotations: EditorAnnotation[];
  pendingSignature: SavedSignature | null;
  selectedGroup: string | null;
  onSelect: (group: string | null) => void;
  onAdd: (annotations: EditorAnnotation[]) => void;
  /** Replaces the annotations having the same ids. */
  onChange: (annotations: EditorAnnotation[]) => void;
  onDelete: (group: string) => void;
  onSignaturePlaced: () => void;
}

interface Drag {
  mode: "move" | "resize";
  group: EditorAnnotation[];
  box: Box;
  from: AnnotationPoint;
  /** Distance between the pointer and the dragged corner. */
  grip: AnnotationPoint;
  transform: Transform | null;
}

interface TextInput {
  at: AnnotationPoint;
  value: string;
  /** Note being corrected, if not a new one. */
  editing?: EditorAnnotation;
}

/** Transparent layer over the page where annotations are drawn, selected and moved. */
export const AnnotationLayer: React.FC<AnnotationLayerProps> = ({
  pageKey,
  page,
  tool,
  color,
  annotations,
  pendingSignature,
  selectedGroup,
  onSelect,
  onAdd,
  onChange,
  onDelete,
  onSignaturePlaced,
}) => {
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [draft, setDraft, liveDraft] = useLiveState<EditorAnnotation | null>(null);
  const [drag, setDrag, liveDrag] = useLiveState<Drag | null>(null);
  const [textInput, setTextInput] = useState<TextInput | null>(null);
  const { widthPx, heightPx } = page;

  const groups = useMemo(() => {
    const byId = new Map<string, EditorAnnotation[]>();
    for (const a of annotations) {
      if (a.pageKey !== pageKey) continue;
      const group = byId.get(a.group);
      if (group) group.push(a);
      else byId.set(a.group, [a]);
    }
    return [...byId];
  }, [annotations, pageKey]);

  /** Converts the pointer position to 0..1 coordinates of the page. */
  const pointAt = (e: React.PointerEvent): AnnotationPoint => {
    const rect = svgRef.current!.getBoundingClientRect();
    const unit = (value: number) => Math.max(0, Math.min(1, value));
    return {
      x: unit((e.clientX - rect.left) / rect.width),
      y: unit((e.clientY - rect.top) / rect.height),
    };
  };

  const create = (
    fields: Pick<EditorAnnotation, "kind" | "points"> & Partial<EditorAnnotation>
  ): EditorAnnotation => {
    const id = crypto.randomUUID();
    return {
      id,
      group: id,
      pageKey,
      color,
      opacity: 1,
      stroke_width: STROKE_WIDTH,
      rotation: 0,
      ...fields,
    };
  };

  /** Adds the strokes of a signature around the clicked point. */
  const placeSignature = (signature: SavedSignature, at: AnnotationPoint) => {
    const height = (SIGNATURE_WIDTH * widthPx * SIGNATURE_RATIO) / heightPx;
    const left = Math.max(0, Math.min(1 - SIGNATURE_WIDTH, at.x - SIGNATURE_WIDTH / 2));
    const top = Math.max(0, Math.min(1 - height, at.y - height / 2));
    const group = crypto.randomUUID();
    onAdd(
      signature.strokes.map((stroke) =>
        create({
          group,
          kind: "signature",
          stroke_width: 0.0038,
          points: stroke.map((p) => ({ x: left + p.x * SIGNATURE_WIDTH, y: top + p.y * height })),
        })
      )
    );
    onSignaturePlaced();
    onSelect(group);
  };

  /** Adds the written note, or updates the one being edited. */
  const commitText = () => {
    if (!textInput) return;
    const text = textInput.value.trim();
    const { editing, at } = textInput;
    setTextInput(null);
    if (editing) {
      if (!text) onDelete(editing.group);
      else if (text !== editing.text) onChange([{ ...editing, text }]);
    } else if (text) {
      onAdd([
        create({ kind: "text", stroke_width: 0.003, points: [at], text, font_size_pt: DEFAULT_FONT_PT }),
      ]);
    }
  };

  /** Starts drawing, moving or resizing, depending on the tool and on what is clicked. */
  const handlePointerDown = (e: React.PointerEvent<SVGSVGElement>) => {
    if (e.button !== 0) return;
    commitText();
    const at = pointAt(e);
    if (tool === "select") {
      onSelect(null);
    } else if (tool === "signature") {
      if (pendingSignature) placeSignature(pendingSignature, at);
    } else if (tool === "text") {
      setTextInput({ at, value: "" });
    } else {
      svgRef.current!.setPointerCapture(e.pointerId);
      setDraft(
        create({
          kind: tool,
          opacity: tool === "highlight" ? 0.44 : 1,
          points: tool === "ink" ? [at] : [at, at],
        })
      );
    }
  };

  const startDrag = (
    e: React.PointerEvent,
    mode: Drag["mode"],
    id: string,
    group: EditorAnnotation[],
    box: Box
  ) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    commitText();
    svgRef.current!.setPointerCapture(e.pointerId);
    onSelect(id);
    const from = pointAt(e);
    const grip = { x: box.x + box.w - from.x, y: box.y + box.h - from.y };
    setDrag({ mode, group, box, from, grip, transform: null });
  };

  /** Updates what is being drawn or moved. */
  const handlePointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
    const at = pointAt(e);
    const draft = liveDraft.current;
    const drag = liveDrag.current;
    if (draft) {
      const kept = draft.kind === "ink" ? draft.points : draft.points.slice(0, 1);
      setDraft({ ...draft, points: [...kept, at] });
    } else if (drag) {
      const { mode, group, box, from, grip } = drag;
      const transform =
        mode === "move"
          ? moveBy(box, at.x - from.x, at.y - from.y)
          : resizeTo(group, box, { x: at.x + grip.x, y: at.y + grip.y }, page);
      setDrag({ ...drag, transform });
    }
  };

  /** Turns the finished gesture into one step of the history. */
  const handlePointerUp = () => {
    const draft = liveDraft.current;
    const drag = liveDrag.current;
    if (draft) {
      const [a, b] = draft.points;
      const visible =
        b && (draft.kind === "ink" || Math.abs(b.x - a.x) > 0.005 || Math.abs(b.y - a.y) > 0.005);
      if (visible) onAdd([draft]);
      setDraft(null);
    }
    // One step in the history per drag, not one per pointer movement.
    if (drag?.transform) {
      const { sx, sy, dx, dy } = drag.transform;
      if (sx !== 1 || sy !== 1 || dx !== 0 || dy !== 0) {
        onChange(drag.group.map((a) => transformAnnotation(a, drag.transform!)));
      }
    }
    setDrag(null);
  };

  const toPx = (box: Box) => ({
    x: box.x * widthPx - HIT_PADDING_PX,
    y: box.y * heightPx - HIT_PADDING_PX,
    width: box.w * widthPx + HIT_PADDING_PX * 2,
    height: box.h * heightPx + HIT_PADDING_PX * 2,
  });

  return (
    <div style={{ position: "absolute", inset: 0 }}>
      <svg
        ref={svgRef}
        viewBox={`0 0 ${widthPx} ${heightPx}`}
        className="annotation-layer"
        style={{ cursor: tool === "select" ? "default" : "crosshair" }}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        // Listened to here because pointer capture sends the clicks to this element.
        onDoubleClick={() => {
          const note = groups.find(([id]) => id === selectedGroup)?.[1][0];
          if (note?.kind !== "text") return;
          setTextInput({ at: note.points[0], value: note.text ?? "", editing: note });
        }}
        onPointerCancel={() => {
          setDraft(null);
          setDrag(null);
        }}
        // The browser would otherwise move focus away from the note field that just opened.
        onMouseDown={(e) => {
          e.preventDefault();
          if (!(document.activeElement instanceof HTMLInputElement)) return;
          if (tool !== "text") document.activeElement.blur();
        }}
      >
        {groups.map(([id, original]) => {
          const moving = drag?.transform && drag.group[0].group === id ? drag.transform : null;
          const group = moving ? original.map((a) => transformAnnotation(a, moving)) : original;
          const box = boundsOf(group, page);
          const px = toPx(box);
          const selected = id === selectedGroup;
          const start = (mode: Drag["mode"]) => (e: React.PointerEvent) =>
            startDrag(e, mode, id, original, box);
          return (
            <g key={id} data-group={id}>
              {textInput?.editing?.group !== id &&
                group.map((a) => <AnnotationShape key={a.id} annotation={a} page={page} />)}
              {tool === "select" && (
                <rect
                  {...px}
                  className={`annotation-hit${selected ? " selected" : ""}`}
                  onPointerDown={start("move")}
                />
              )}
              {tool === "select" && selected && (
                <circle
                  className="annotation-handle"
                  cx={px.x + px.width}
                  cy={px.y + px.height}
                  r={6}
                  onPointerDown={start("resize")}
                />
              )}
            </g>
          );
        })}
        {draft && <AnnotationShape annotation={draft} page={page} />}
      </svg>

      {textInput && (
        <form
          className="note-input"
          style={{
            left: `${Math.min(72, textInput.at.x * 100)}%`,
            top: `${Math.min(86, textInput.at.y * 100)}%`,
          }}
          onSubmit={(e) => {
            e.preventDefault();
            commitText();
          }}
        >
          <input
            type="text"
            autoFocus
            value={textInput.value}
            placeholder="Scrivi una nota"
            aria-label="Testo della nota"
            onChange={(e) => setTextInput({ ...textInput, value: e.target.value })}
            onKeyDown={(e) => e.key === "Escape" && setTextInput(null)}
          />
          <button type="submit" className="btn-pill small filled">
            Applica
          </button>
        </form>
      )}
    </div>
  );
};
