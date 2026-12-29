import React from "react";
import { DEFAULT_FONT_PT, type PageMetrics } from "./annotationGeometry";
import type { EditorAnnotation } from "./editorState";

interface AnnotationShapeProps {
  annotation: EditorAnnotation;
  page: PageMetrics;
}

/** Draws one annotation the way it will look in the saved PDF. */
export const AnnotationShape: React.FC<AnnotationShapeProps> = ({ annotation, page }) => {
  const { kind, color, rotation } = annotation;
  const points = annotation.points.map((p) => ({ x: p.x * page.widthPx, y: p.y * page.heightPx }));
  const [start, end] = points;
  if (!start) return null;
  const stroke = Math.max(1, annotation.stroke_width * page.widthPx);

  if (kind === "text") {
    return (
      <text
        x={start.x}
        y={start.y}
        transform={`rotate(${rotation} ${start.x} ${start.y})`}
        fill={color}
        fontSize={(annotation.font_size_pt ?? DEFAULT_FONT_PT) * page.pxPerPt}
        fontFamily="Helvetica, Arial, sans-serif"
      >
        {annotation.text}
      </text>
    );
  }
  if (!end) return null;

  if (kind === "ink" || kind === "signature") {
    return (
      <polyline
        points={points.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ")}
        fill="none"
        stroke={color}
        strokeWidth={stroke}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    );
  }

  if (kind === "arrow") {
    const angle = Math.atan2(end.y - start.y, end.x - start.x);
    const head = Math.max(10, Math.min(24, stroke * 4.2));
    const wing = (spread: number) =>
      `${end.x - head * Math.cos(angle + spread)},${end.y - head * Math.sin(angle + spread)}`;
    return (
      <>
        <line
          x1={start.x}
          y1={start.y}
          x2={end.x}
          y2={end.y}
          stroke={color}
          strokeWidth={stroke}
          strokeLinecap="round"
        />
        <polygon points={`${end.x},${end.y} ${wing(-0.45)} ${wing(0.45)}`} fill={color} />
      </>
    );
  }

  const x = Math.min(start.x, end.x);
  const y = Math.min(start.y, end.y);
  const width = Math.abs(end.x - start.x);
  const height = Math.abs(end.y - start.y);

  if (kind === "image") {
    const sideways = rotation % 180 !== 0;
    const [w, h] = sideways ? [height, width] : [width, height];
    const [cx, cy] = [x + width / 2, y + height / 2];
    return (
      <image
        href={annotation.image ?? undefined}
        x={cx - w / 2}
        y={cy - h / 2}
        width={w}
        height={h}
        preserveAspectRatio="none"
        transform={`rotate(${rotation} ${cx} ${cy})`}
      />
    );
  }
  if (kind === "highlight") {
    return (
      <rect
        x={x}
        y={y}
        width={Math.max(4, width)}
        height={Math.max(8, height)}
        fill={color}
        fillOpacity={annotation.opacity}
        style={{ mixBlendMode: "multiply" }}
      />
    );
  }
  return (
    <rect
      x={x}
      y={y}
      width={width}
      height={height}
      fill="none"
      stroke={color}
      strokeWidth={stroke}
      strokeLinejoin="round"
    />
  );
};
