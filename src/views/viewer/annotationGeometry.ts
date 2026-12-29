/** Size, position and transformations of annotations, in 0..1 page coordinates. */
import type { AnnotationKind, AnnotationPoint } from "../../lib/tauri";
import type { EditorAnnotation } from "./editorState";

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Page size on screen. */
export interface PageMetrics {
  widthPx: number;
  heightPx: number;
  pxPerPt: number;
}

export interface Transform {
  /** Point that stays still while scaling. */
  origin: AnnotationPoint;
  sx: number;
  sy: number;
  dx: number;
  dy: number;
}

export const DEFAULT_FONT_PT = 14;
const MIN_FONT_PT = 6;
const MAX_FONT_PT = 200;
const MIN_SIZE_PX = 12;

/** Kinds that would look distorted if width and height changed separately. */
const KEEPS_PROPORTIONS: AnnotationKind[] = ["signature", "ink", "text", "image"];

let measuring: CanvasRenderingContext2D | null = null;
/** Width of a text as drawn on screen. */
function textWidthPx(text: string, fontPx: number): number {
  measuring ??= document.createElement("canvas").getContext("2d");
  if (!measuring) return text.length * fontPx * 0.55;
  measuring.font = `${fontPx}px Helvetica, Arial, sans-serif`;
  return measuring.measureText(text).width;
}

/** Smallest box that contains the points. */
function extent(points: AnnotationPoint[]): Box {
  const xs = points.map((p) => p.x);
  const ys = points.map((p) => p.y);
  const x = xs.reduce((a, b) => Math.min(a, b));
  const y = ys.reduce((a, b) => Math.min(a, b));
  return {
    x,
    y,
    w: xs.reduce((a, b) => Math.max(a, b)) - x,
    h: ys.reduce((a, b) => Math.max(a, b)) - y,
  };
}

/** Points that delimit an annotation. */
function corners(annotation: EditorAnnotation, page: PageMetrics): AnnotationPoint[] {
  if (annotation.kind !== "text") return annotation.points;
  const [anchor] = annotation.points;
  const fontPx = (annotation.font_size_pt ?? DEFAULT_FONT_PT) * page.pxPerPt;
  const width = textWidthPx(annotation.text ?? "", fontPx);
  const angle = (annotation.rotation * Math.PI) / 180;
  const at = (along: number, down: number): AnnotationPoint => ({
    x: anchor.x + (along * Math.cos(angle) - down * Math.sin(angle)) / page.widthPx,
    y: anchor.y + (along * Math.sin(angle) + down * Math.cos(angle)) / page.heightPx,
  });
  return [at(0, -fontPx * 0.78), at(width, fontPx * 0.22)];
}

/** Smallest box that contains all the annotations. */
export function boundsOf(annotations: EditorAnnotation[], page: PageMetrics): Box {
  return extent(annotations.flatMap((a) => corners(a, page)));
}

/** Applies a move or a resize to an annotation. */
export function transformAnnotation(a: EditorAnnotation, t: Transform): EditorAnnotation {
  const keepsProportions = KEEPS_PROPORTIONS.includes(a.kind);
  return {
    ...a,
    points: a.points.map((p) => ({
      x: t.origin.x + (p.x - t.origin.x) * t.sx + t.dx,
      y: t.origin.y + (p.y - t.origin.y) * t.sy + t.dy,
    })),
    stroke_width: keepsProportions ? a.stroke_width * t.sx : a.stroke_width,
    font_size_pt: a.kind === "text" ? (a.font_size_pt ?? DEFAULT_FONT_PT) * t.sx : a.font_size_pt,
  };
}

const clamp = (value: number, min: number, max: number) =>
  Math.max(min, Math.min(Math.max(min, max), value));

/** Moves `box` by a distance, keeping it on the page. */
export function moveBy(box: Box, dx: number, dy: number): Transform {
  return {
    origin: box,
    sx: 1,
    sy: 1,
    dx: clamp(dx, -box.x, 1 - box.x - box.w),
    dy: clamp(dy, -box.y, 1 - box.y - box.h),
  };
}

/** Drags the bottom-right corner of `box` to `corner`, keeping it on the page. */
export function resizeTo(
  annotations: EditorAnnotation[],
  box: Box,
  corner: AnnotationPoint,
  page: PageMetrics
): Transform {
  const scale = (size: number, target: number, room: number, sizePx: number) =>
    sizePx < 1 ? 1 : clamp(target / size, MIN_SIZE_PX / sizePx, room / size);
  let sx = scale(box.w, corner.x - box.x, 1 - box.x, box.w * page.widthPx);
  let sy = scale(box.h, corner.y - box.y, 1 - box.y, box.h * page.heightPx);

  if (annotations.some((a) => KEEPS_PROPORTIONS.includes(a.kind))) {
    const wide = box.w * page.widthPx >= 1;
    const tall = box.h * page.heightPx >= 1;
    const wanted = Math.max(
      wide ? (corner.x - box.x) / box.w : 0,
      tall ? (corner.y - box.y) / box.h : 0
    );
    const largestPx = Math.max(box.w * page.widthPx, box.h * page.heightPx, 1);
    const room = Math.min(
      wide ? (1 - box.x) / box.w : Infinity,
      tall ? (1 - box.y) / box.h : Infinity
    );
    let scaled = clamp(wanted, MIN_SIZE_PX / largestPx, room);
    for (const a of annotations) {
      if (a.kind !== "text") continue;
      const size = a.font_size_pt ?? DEFAULT_FONT_PT;
      scaled = clamp(scaled, MIN_FONT_PT / size, MAX_FONT_PT / size);
    }
    sx = sy = scaled;
  }
  return { origin: box, sx, sy, dx: 0, dy: 0 };
}
