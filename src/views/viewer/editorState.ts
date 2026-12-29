/**
 * Pending edits of the open PDF. Nothing here touches the disk: pages and annotations form
 * immutable snapshots, so undo/redo and "has unsaved changes" come down to picking a snapshot.
 */
import type {
  AnnotationKind,
  AnnotationPoint,
  PageAnnotation,
  PdfDocumentInfo,
  PdfEdits,
} from "../../lib/tauri";

export interface EditorPage {
  /** Stable identity: it does not change when pages move. */
  key: number;
  /** 1-based page in the file on disk, or null for a new blank page. */
  source: number | null;
  /** Size in points before `rotation` is applied. */
  widthPt: number;
  heightPt: number;
  /** Unsaved clockwise rotation: 0, 90, 180 or 270. */
  rotation: number;
}

export interface EditorAnnotation extends Omit<PageAnnotation, "page_number"> {
  pageKey: number;
  /** Annotations sharing a group act as one object, like the strokes of a signature. */
  group: string;
}

/** Pictures are added from a file, so they have no drawing tool. */
export type Tool = "select" | Exclude<AnnotationKind, "image">;

export interface Snapshot {
  pages: EditorPage[];
  annotations: EditorAnnotation[];
}

export interface EditorHistory {
  past: Snapshot[];
  present: Snapshot;
  future: Snapshot[];
  /** Snapshot matching the file on disk. */
  saved: Snapshot;
}

export type EditorAction =
  | { type: "load"; doc: PdfDocumentInfo }
  | { type: "edit"; edit: (current: Snapshot) => Snapshot }
  | { type: "undo" }
  | { type: "redo" };

const EMPTY: Snapshot = { pages: [], annotations: [] };
export const EMPTY_HISTORY: EditorHistory = { past: [], present: EMPTY, future: [], saved: EMPTY };

/** Applies an action to the undo/redo history. */
export function editorReducer(state: EditorHistory, action: EditorAction): EditorHistory {
  const { past, present, future } = state;
  switch (action.type) {
    case "load": {
      const loaded: Snapshot = {
        pages: action.doc.pages.map((p) => ({
          key: p.page_number,
          source: p.page_number,
          widthPt: p.width_pt,
          heightPt: p.height_pt,
          rotation: 0,
        })),
        annotations: [],
      };
      return { past: [], present: loaded, future: [], saved: loaded };
    }
    case "edit": {
      const next = action.edit(present);
      if (next === present) return state;
      return { ...state, past: [...past, present], present: next, future: [] };
    }
    case "undo":
      if (past.length === 0) return state;
      return {
        ...state,
        past: past.slice(0, -1),
        present: past[past.length - 1],
        future: [present, ...future],
      };
    case "redo":
      if (future.length === 0) return state;
      return { ...state, past: [...past, present], present: future[0], future: future.slice(1) };
  }
}

/** Page size in points as displayed, with the unsaved rotation applied. */
export function displayedSize(page: EditorPage): { width: number; height: number } {
  return page.rotation % 180 === 0
    ? { width: page.widthPt, height: page.heightPt }
    : { width: page.heightPt, height: page.widthPt };
}

/** Turns a page, and what is on it, by 90 degrees. */
export function rotatePage(state: Snapshot, key: number): Snapshot {
  const page = state.pages.find((p) => p.key === key);
  if (!page) return state;
  const { width, height } = displayedSize(page);
  const turnPoint = (p: AnnotationPoint): AnnotationPoint => ({ x: 1 - p.y, y: p.x });
  return {
    pages: state.pages.map((p) =>
      p.key === key ? { ...p, rotation: (p.rotation + 90) % 360 } : p
    ),
    // Annotations turn with their page; stroke widths are relative to the page width.
    annotations: state.annotations.map((a) =>
      a.pageKey === key
        ? {
            ...a,
            points: a.points.map(turnPoint),
            stroke_width: (a.stroke_width * width) / height,
            rotation: (a.rotation + 90) % 360,
          }
        : a
    ),
  };
}

/** Removes a page together with its annotations. */
export function deletePage(state: Snapshot, key: number): Snapshot {
  return {
    pages: state.pages.filter((p) => p.key !== key),
    annotations: state.annotations.filter((a) => a.pageKey !== key),
  };
}

/** Changes the position of a page. */
export function movePage(state: Snapshot, from: number, to: number): Snapshot {
  if (from === to || !state.pages[from] || !state.pages[to]) return state;
  const pages = [...state.pages];
  const [moved] = pages.splice(from, 1);
  pages.splice(to, 0, moved);
  return { ...state, pages };
}

/** Inserts a blank page at `index`, as large as the page before it (or after, at the start). */
export function insertBlankPage(state: Snapshot, index: number, key: number): Snapshot {
  const { width, height } = displayedSize(state.pages[Math.max(0, index - 1)]);
  const blank: EditorPage = { key, source: null, widthPt: width, heightPt: height, rotation: 0 };
  const pages = [...state.pages];
  pages.splice(index, 0, blank);
  return { ...state, pages };
}

/** Removes one object, such as all the strokes of a signature. */
export function deleteGroup(state: Snapshot, group: string): Snapshot {
  return { ...state, annotations: state.annotations.filter((a) => a.group !== group) };
}

/** Replaces the annotations having the same ids. */
export function updateAnnotations(state: Snapshot, changed: EditorAnnotation[]): Snapshot {
  const byId = new Map(changed.map((a) => [a.id, a]));
  return { ...state, annotations: state.annotations.map((a) => byId.get(a.id) ?? a) };
}

/** Converts pages (all of them, or a subset to extract) to the request the backend expects. */
export function toPdfEdits(
  pages: EditorPage[],
  annotations: EditorAnnotation[],
  flatten: boolean
): PdfEdits {
  const pageNumbers = new Map(pages.map((p, index) => [p.key, index + 1]));
  return {
    pages: pages.map((p) => ({
      source: p.source,
      rotate: p.rotation,
      width_pt: p.widthPt,
      height_pt: p.heightPt,
    })),
    annotations: annotations.flatMap(({ pageKey, group: _group, ...annotation }) => {
      const page_number = pageNumbers.get(pageKey);
      return page_number ? [{ ...annotation, page_number }] : [];
    }),
    flatten,
  };
}
