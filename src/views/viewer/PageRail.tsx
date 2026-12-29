import React, { Fragment, useEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUp, Download, Plus, Trash2 } from "lucide-react";
import { displayedSize, type EditorPage } from "./editorState";
import { PageImage } from "./PageImage";

interface PageRailProps {
  pages: EditorPage[];
  currentIndex: number;
  thumbnails: Record<number, string>;
  onRequestThumbnail: (source: number) => void;
  onSelect: (index: number) => void;
  onMove: (from: number, to: number) => void;
  onExtract: (index: number) => void;
  onDelete: (index: number) => void;
  /** Inserts a blank page that will have this index. */
  onInsertBlank: (index: number) => void;
}

/** Side column with the page thumbnails. */
export const PageRail: React.FC<PageRailProps> = ({
  pages,
  currentIndex,
  thumbnails,
  onRequestThumbnail,
  onSelect,
  onMove,
  onExtract,
  onDelete,
  onInsertBlank,
}) => {
  const railRef = useRef<HTMLElement | null>(null);
  const [dragIndex, setDragIndex] = useState<number | null>(null);

  // Thumbnails are requested only when a page is about to scroll into view.
  useEffect(() => {
    const rail = railRef.current;
    if (!rail) return;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const source = Number((entry.target as HTMLElement).dataset.source);
          if (entry.isIntersecting && source) onRequestThumbnail(source);
        }
      },
      { root: rail, rootMargin: "220px 0px" }
    );
    rail.querySelectorAll("[data-source]").forEach((node) => observer.observe(node));
    return () => observer.disconnect();
  }, [pages, onRequestThumbnail]);

  /** The "+" between two thumbnails. */
  const insertButton = (index: number) => {
    const label =
      index === 0
        ? "Aggiungi una pagina vuota all'inizio"
        : `Aggiungi una pagina vuota dopo la ${index}`;
    return (
      <button
        type="button"
        className="insert-page"
        title={label}
        aria-label={label}
        onClick={() => onInsertBlank(index)}
      >
        <Plus size={13} strokeWidth={2} />
      </button>
    );
  };

  return (
    <aside ref={railRef} className="page-rail">
      <span className="row-sub">Pagine</span>
      {insertButton(0)}

      {pages.map((page, index) => {
        const { width, height } = displayedSize(page);
        const actions = [
          { title: "Sposta su", icon: ArrowUp, disabled: index === 0, run: () => onMove(index, index - 1) },
          {
            title: "Sposta giù",
            icon: ArrowDown,
            disabled: index === pages.length - 1,
            run: () => onMove(index, index + 1),
          },
          { title: "Estrai questa pagina", icon: Download, disabled: false, run: () => onExtract(index) },
          {
            title: "Rimuovi questa pagina",
            icon: Trash2,
            disabled: pages.length === 1,
            run: () => onDelete(index),
          },
        ];
        return (
          <Fragment key={page.key}>
            <div
              data-source={page.source ?? undefined}
              className={`page-thumb${index === currentIndex ? " active" : ""}`}
              draggable
              onDragStart={() => setDragIndex(index)}
              onDragEnd={() => setDragIndex(null)}
              onDragOver={(e) => e.preventDefault()}
              onDrop={() => {
                if (dragIndex !== null) onMove(dragIndex, index);
                setDragIndex(null);
              }}
              onClick={() => onSelect(index)}
            >
              <div className="page-thumb-image" style={{ aspectRatio: `${width / Math.max(1, height)}` }}>
                <PageImage
                  page={page}
                  url={page.source === null ? null : thumbnails[page.source]}
                  alt={`Pagina ${index + 1}`}
                />
              </div>
              <div className="split-row">
                <span className="row-sub tabular">{index + 1}</span>
                <div style={{ display: "flex", gap: 1 }}>
                  {actions.map(({ title, icon: Icon, disabled, run }) => (
                    <button
                      key={title}
                      type="button"
                      className="btn-icon tiny"
                      title={title}
                      aria-label={title}
                      disabled={disabled}
                      onClick={(e) => {
                        e.stopPropagation();
                        run();
                      }}
                    >
                      <Icon size={12} strokeWidth={1.75} />
                    </button>
                  ))}
                </div>
              </div>
            </div>
            {insertButton(index + 1)}
          </Fragment>
        );
      })}
    </aside>
  );
};
