import React from "react";
import { displayedSize, type EditorPage } from "./editorState";

interface PageImageProps {
  page: EditorPage;
  url: string | null | undefined;
  alt: string;
}

/** Fills its container with the page bitmap, turned by the page's unsaved rotation. */
export const PageImage: React.FC<PageImageProps> = ({ page, url, alt }) => {
  if (!url) return null;
  const { width, height } = displayedSize(page);
  const sideways = page.rotation % 180 !== 0;
  return (
    <img
      src={url}
      alt={alt}
      draggable={false}
      className="page-image"
      style={{
        width: sideways ? `${(height / width) * 100}%` : "100%",
        height: sideways ? `${(width / height) * 100}%` : "100%",
        transform: `translate(-50%, -50%) rotate(${page.rotation}deg)`,
      }}
    />
  );
};
