import React, { useEffect, useRef } from "react";
import { X } from "lucide-react";

interface TextDialogProps {
  title: string;
  onClose: () => void;
  children: React.ReactNode;
}

/** Scrollable dialog for documents such as the privacy notice and the licenses. */
export const TextDialog: React.FC<TextDialogProps> = ({ title, onClose, children }) => {
  const ref = useRef<HTMLDialogElement | null>(null);

  useEffect(() => ref.current?.showModal(), []);

  return (
    <dialog
      ref={ref}
      className="text-dialog"
      aria-label={title}
      onClose={onClose}
      onClick={(e) => e.target === ref.current && onClose()}
    >
      <div className="text-dialog-content">
        <div className="split-row text-dialog-header">
          <h2 className="sheet-title">{title}</h2>
          <button type="button" className="btn-icon" onClick={onClose} aria-label="Chiudi">
            <X size={18} strokeWidth={1.75} />
          </button>
        </div>
        <div className="text-dialog-body" tabIndex={0}>
          {children}
        </div>
      </div>
    </dialog>
  );
};
