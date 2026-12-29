/** Loads page bitmaps from the PDF engine: one sharp image for the current page plus thumbnails. */
import { useCallback, useEffect, useRef, useState } from "react";
import { pdfRenderPage, pdfRenderThumbnail, type PdfDocumentInfo } from "../../lib/tauri";

const THUMBNAIL_WIDTH = 168;
const RENDER_DELAY_MS = 90;

interface PageImage {
  doc: PdfDocumentInfo;
  source: number;
  url: string;
}

/** Renders `source` at the resolution the current zoom needs. Returns null until it is ready. */
export function usePageImage(
  doc: PdfDocumentInfo | null,
  source: number | null,
  zoom: number,
  onError: (err: unknown) => void
): string | null {
  const [image, setImage] = useState<PageImage | null>(null);

  useEffect(() => {
    if (!doc || source === null) return;
    let cancelled = false;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const dpi = Math.round(Math.max(72, Math.min(320, 96 * dpr * (zoom / 100))));
    const timer = window.setTimeout(() => {
      pdfRenderPage(doc.path, source, dpi)
        .then((page) => {
          if (!cancelled) setImage({ doc, source, url: page.data_url });
        })
        .catch((err) => {
          if (!cancelled) onError(err);
        });
    }, RENDER_DELAY_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [doc, source, zoom, onError]);

  return image && image.doc === doc && image.source === source ? image.url : null;
}

/** Thumbnails by source page, loaded once each when `request` is called. */
export function useThumbnails(doc: PdfDocumentInfo | null) {
  const [loaded, setLoaded] = useState<{ doc: PdfDocumentInfo | null; urls: Record<number, string> }>(
    { doc: null, urls: {} }
  );
  const requested = useRef(new Set<number>());

  useEffect(() => {
    requested.current = new Set();
    setLoaded({ doc, urls: {} });
  }, [doc]);

  const request = useCallback(
    (source: number) => {
      const pending = requested.current;
      if (!doc || pending.has(source)) return;
      pending.add(source);
      pdfRenderThumbnail(doc.path, source, THUMBNAIL_WIDTH)
        .then((page) =>
          setLoaded((prev) =>
            prev.doc === doc
              ? { doc, urls: { ...prev.urls, [source]: page.data_url } }
              : prev
          )
        )
        .catch(() => pending.delete(source));
    },
    [doc]
  );

  return { thumbnails: loaded.doc === doc ? loaded.urls : {}, requestThumbnail: request };
}
