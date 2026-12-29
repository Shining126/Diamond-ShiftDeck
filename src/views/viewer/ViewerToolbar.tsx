import React from "react";
import {
  FilePlus2,
  FolderOpen,
  Layers,
  Minus,
  PanelLeft,
  Pencil,
  Plus,
  Printer,
  Redo2,
  RotateCw,
  Save,
  Undo2,
} from "lucide-react";

interface ViewerToolbarProps {
  fileName: string;
  filePath: string;
  dirty: boolean;
  saving: boolean;
  printing: boolean;
  zoom: number;
  railOpen: boolean;
  annotating: boolean;
  canUndo: boolean;
  canRedo: boolean;
  onToggleRail: () => void;
  onOpen: () => void;
  onZoomBy: (delta: number) => void;
  onZoomReset: () => void;
  onUndo: () => void;
  onRedo: () => void;
  onRotate: () => void;
  onToggleAnnotate: () => void;
  onSave: () => void;
  onSaveCopy: () => void;
  onConvert: () => void;
  onPrint: () => void;
}

const IconAction: React.FC<{
  label: string;
  icon: React.ElementType;
  onClick: () => void;
  disabled?: boolean;
  active?: boolean;
}> = ({ label, icon: Icon, onClick, disabled, active }) => (
  <button
    type="button"
    className={`btn-icon compact${active ? " active" : ""}`}
    title={label}
    aria-label={label}
    disabled={disabled}
    onClick={onClick}
  >
    <Icon size={17} strokeWidth={1.75} />
  </button>
);

/** Top bar: open, undo, zoom, rotate, annotate, print and save. */
export const ViewerToolbar: React.FC<ViewerToolbarProps> = (props) => (
  <header className="viewer-toolbar">
    <div className="toolbar-group" style={{ flex: 1, minWidth: 0 }}>
      <IconAction
        label="Mostra o nascondi le pagine"
        icon={PanelLeft}
        active={props.railOpen}
        onClick={props.onToggleRail}
      />
      <button type="button" className="btn-pill" onClick={props.onOpen}>
        <FolderOpen size={15} strokeWidth={1.75} />
        Apri
      </button>
      <div style={{ minWidth: 0 }}>
        <div className="row-title truncate" title={props.filePath}>
          {props.fileName}
        </div>
        {props.dirty && <div className="row-sub truncate">Modifiche non salvate</div>}
      </div>
    </div>

    <div className="toolbar-group">
      <IconAction label="Annulla (Ctrl+Z)" icon={Undo2} disabled={!props.canUndo} onClick={props.onUndo} />
      <IconAction label="Ripristina (Ctrl+Y)" icon={Redo2} disabled={!props.canRedo} onClick={props.onRedo} />
      <div className="zoom-control">
        <IconAction label="Riduci zoom" icon={Minus} onClick={() => props.onZoomBy(-20)} />
        <button
          type="button"
          className="zoom-value tabular"
          title="Torna al 100%"
          onClick={props.onZoomReset}
        >
          {props.zoom}%
        </button>
        <IconAction label="Aumenta zoom" icon={Plus} onClick={() => props.onZoomBy(20)} />
      </div>
      <button
        type="button"
        className="btn-pill"
        title="Ruota la pagina corrente"
        onClick={props.onRotate}
      >
        <RotateCw size={15} strokeWidth={1.75} />
        <span className="btn-label">Ruota</span>
      </button>
      <button
        type="button"
        className={`btn-pill${props.annotating ? " active" : ""}`}
        title="Annota la pagina"
        aria-pressed={props.annotating}
        onClick={props.onToggleAnnotate}
      >
        <Pencil size={15} strokeWidth={1.75} />
        <span className="btn-label">Annota</span>
      </button>
      <IconAction label="Stampa (Ctrl+P)" icon={Printer} disabled={props.printing} onClick={props.onPrint} />
      <IconAction label="Converti questo PDF" icon={Layers} onClick={props.onConvert} />
      <IconAction label="Salva una copia" icon={FilePlus2} disabled={props.saving} onClick={props.onSaveCopy} />
      <button
        type="button"
        className="btn-pill filled"
        title="Salva (Ctrl+S)"
        disabled={!props.dirty || props.saving}
        onClick={props.onSave}
      >
        <Save size={15} strokeWidth={1.75} />
        <span className="btn-label">Salva</span>
      </button>
    </div>
  </header>
);
