/** Settings: File Explorer integration, updates, appearance and legal information. */
import React, { lazy, Suspense, useEffect, useState } from "react";
import {
  AlertTriangle,
  ChevronDown,
  Download,
  FolderKey,
  Library,
  Lock,
  Palette,
  Scale,
} from "lucide-react";
import versionFile from "../../version.json";
import { TextDialog } from "../components/TextDialog";
import {
  checkUpdates,
  downloadUpdate,
  getContextMenuStatus,
  installUpdate,
  openSourcePage,
  setContextMenuEnabled,
  setWin11ModernMenuEnabled,
  type ContextMenuStatus,
  type LaunchContext,
  type Notify,
  type UpdateStatus,
} from "../lib/tauri";
import {
  DEFAULT_DARK_THEME_ID,
  DEFAULT_LIGHT_THEME_ID,
  SHIFTDECK_THEMES,
  SYSTEM_THEME_ID,
} from "../theme/themes";

const MAIN_THEMES = [
  { id: DEFAULT_LIGHT_THEME_ID, label: "Chiaro" },
  { id: DEFAULT_DARK_THEME_ID, label: "Scuro" },
  { id: SYSTEM_THEME_ID, label: "Sistema" },
];
const OTHER_THEMES = SHIFTDECK_THEMES.filter((t) => !MAIN_THEMES.some((m) => m.id === t.id));

const loadDocuments = () => import("./settings-documents");
const DOCUMENTS = {
  privacy: {
    title: "Privacy",
    Content: lazy(() => loadDocuments().then((m) => ({ default: m.PrivacyDocument }))),
  },
  license: {
    title: "Licenza dell'app",
    Content: lazy(() => loadDocuments().then((m) => ({ default: m.LicenseDocument }))),
  },
  libraries: {
    title: "Librerie di terze parti",
    Content: lazy(() => loadDocuments().then((m) => ({ default: m.LibrariesDocument }))),
  },
};

const formatDate = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString("it-IT", { dateStyle: "long" });

interface SettingsViewProps {
  activeThemeId: string;
  onSelectTheme: (id: string) => void;
  launchCtx: LaunchContext;
  onNotify: Notify;
}

const SettingRow: React.FC<{
  icon: React.ElementType;
  title: string;
  description?: string;
  tone?: "positive" | "negative";
  children?: React.ReactNode;
}> = ({ icon: Icon, title, description, tone, children }) => (
  <div className="list-row">
    <div className={`row-icon${tone ? ` ${tone}` : ""}`}>
      <Icon size={18} strokeWidth={1.75} />
    </div>
    <div style={{ flex: 1, minWidth: 0 }}>
      <div className="row-title">{title}</div>
      {description && <div className="row-sub">{description}</div>}
    </div>
    {children}
  </div>
);

/** The settings page. */
export const SettingsView: React.FC<SettingsViewProps> = ({
  activeThemeId,
  onSelectTheme,
  launchCtx,
  onNotify,
}) => {
  const [showOtherThemes, setShowOtherThemes] = useState(false);
  const [menuStatus, setMenuStatus] = useState<ContextMenuStatus | null>(null);
  const [changingMenu, setChangingMenu] = useState(false);
  const [update, setUpdate] = useState<UpdateStatus | null>(null);
  const [checking, setChecking] = useState(false);
  // Percentage while downloading, "ready" once the new version can be installed.
  const [download, setDownload] = useState<number | "ready" | null>(null);
  const [showChangelog, setShowChangelog] = useState(false);
  const [documentId, setDocumentId] = useState<keyof typeof DOCUMENTS | null>(null);
  const openDocument = documentId && DOCUMENTS[documentId];
  const activeOtherTheme = OTHER_THEMES.find((t) => t.id === activeThemeId);

  useEffect(() => {
    void getContextMenuStatus().then(setMenuStatus).catch(() => {});
  }, []);

  const changeMenu = async (
    update: (enabled: boolean) => Promise<ContextMenuStatus>,
    enabled: boolean
  ) => {
    setChangingMenu(true);
    try {
      setMenuStatus(await update(enabled));
      onNotify(enabled ? "Menu attivato" : "Menu disattivato", "positive");
    } catch (err) {
      onNotify(`Operazione non riuscita: ${String(err)}`, "negative");
    } finally {
      setChangingMenu(false);
    }
  };

  const menuButton = (
    registered: boolean | undefined,
    update: (enabled: boolean) => Promise<ContextMenuStatus>
  ) => (
    <button
      type="button"
      className={`btn-pill${registered ? "" : " filled"}`}
      disabled={changingMenu || !menuStatus}
      onClick={() => changeMenu(update, !registered)}
    >
      {registered ? "Disattiva" : "Attiva"}
    </button>
  );

  /** Asks GitHub for the latest version. */
  const handleCheckUpdates = async () => {
    setChecking(true);
    try {
      const status = await checkUpdates();
      setUpdate(status);
      if (status.available) setShowChangelog(true);
    } catch (err) {
      onNotify(String(err), "negative");
    } finally {
      setChecking(false);
    }
  };

  /** Downloads the new version if needed, then installs it and restarts the app. */
  const handleUpdate = async () => {
    try {
      if (download !== "ready") {
        setDownload(0);
        await downloadUpdate(setDownload);
        setDownload("ready");
      }
      await installUpdate();
    } catch (err) {
      setDownload(null);
      onNotify(`Aggiornamento non riuscito: ${String(err)}`, "negative");
    }
  };

  /** Opens the source code page. */
  const handleOpenSource = async () => {
    try {
      await openSourcePage();
    } catch (err) {
      onNotify(`Impossibile aprire il browser: ${String(err)}`, "negative");
    }
  };

  const documentButton = (id: keyof typeof DOCUMENTS) => (
    <button
      type="button"
      className="btn-pill"
      aria-label={`Leggi: ${DOCUMENTS[id].title}`}
      onClick={() => setDocumentId(id)}
    >
      Leggi
    </button>
  );

  return (
    <div className="page-scroll">
      <div className="page-column">
        <h1 className="page-title">Impostazioni</h1>

        {!launchCtx.pdfium_ready && (
          <div className="card grouped" style={{ marginTop: 18 }}>
            <SettingRow
              icon={AlertTriangle}
              tone="negative"
              title="I PDF non si possono aprire"
              description="Manca il componente PDFium. Scarica di nuovo l'app."
            />
          </div>
        )}
        {!launchCtx.ffmpeg_ready && (
          <div className="card grouped" style={{ marginTop: 18 }}>
            <SettingRow
              icon={AlertTriangle}
              tone="negative"
              title="I video non si possono convertire"
              description="Manca il componente FFmpeg. Scarica di nuovo l'app."
            />
          </div>
        )}

        <h2 className="section-title">Menu di Esplora file</h2>
        <div className="card grouped">
          {menuStatus?.win11_modern_available && (
            <SettingRow
              icon={FolderKey}
              tone={menuStatus?.win11_modern_registered ? "positive" : undefined}
              title="Menu di Windows 11"
              description="Compare subito, senza “Mostra altre opzioni”. Disattivandolo si rimuovono entrambi."
            >
              {menuButton(menuStatus?.win11_modern_registered, setWin11ModernMenuEnabled)}
            </SettingRow>
          )}
          <SettingRow
            icon={FolderKey}
            tone={menuStatus?.registered ? "positive" : undefined}
            title="Menu del tasto destro"
            description="Converti i file da Esplora file. In Windows 11 è sotto “Mostra altre opzioni”."
          >
            {menuButton(menuStatus?.registered, setContextMenuEnabled)}
          </SettingRow>
        </div>

        <h2 className="section-title">Aggiornamenti</h2>
        <div className="card grouped">
          <SettingRow
            icon={Download}
            title={`Versione ${launchCtx.version}`}
            description={
              !update
                ? "Il controllo parte solo quando lo chiedi."
                : update.available
                  ? `È disponibile la versione ${update.latest}. L'app si riavvierà.`
                  : "Hai già l'ultima versione."
            }
          >
            {update?.available ? (
              <button
                type="button"
                className="btn-pill filled"
                disabled={typeof download === "number"}
                onClick={handleUpdate}
              >
                {typeof download === "number"
                  ? `Scarico… ${download}%`
                  : download === "ready"
                    ? "Installa e riavvia"
                    : "Aggiorna"}
              </button>
            ) : (
              <button
                type="button"
                className="btn-pill"
                disabled={checking}
                onClick={handleCheckUpdates}
              >
                {checking ? "Controllo…" : "Controlla aggiornamenti"}
              </button>
            )}
          </SettingRow>
        </div>
        <button
          type="button"
          className="btn-text disclosure"
          aria-expanded={showChangelog}
          onClick={() => setShowChangelog((v) => !v)}
        >
          Novità delle versioni
          <ChevronDown size={15} strokeWidth={1.75} />
        </button>
        {showChangelog && (
          <div className="card changelog">
            {(update?.changelog ?? versionFile.changelog).map((release) => (
              <section key={release.version}>
                <div className="split-row">
                  <h3 className="row-title">Versione {release.version}</h3>
                  <span className="row-sub">{formatDate(release.date)}</span>
                </div>
                <ul>
                  {release.changes.map((change) => (
                    <li key={change}>{change}</li>
                  ))}
                </ul>
              </section>
            ))}
          </div>
        )}

        <h2 className="section-title">Aspetto</h2>
        <div className="card grouped">
          <SettingRow icon={Palette} title="Tema" description={activeOtherTheme?.name}>
            <div className="segmented">
              {MAIN_THEMES.map(({ id, label }) => (
                <button
                  key={id}
                  type="button"
                  className={`segmented-item${activeThemeId === id ? " active" : ""}`}
                  aria-pressed={activeThemeId === id}
                  onClick={() => onSelectTheme(id)}
                >
                  {label}
                </button>
              ))}
            </div>
          </SettingRow>
        </div>

        <button
          type="button"
          className="btn-text disclosure"
          aria-expanded={showOtherThemes}
          onClick={() => setShowOtherThemes((v) => !v)}
        >
          Altri temi
          <ChevronDown size={15} strokeWidth={1.75} />
        </button>
        {showOtherThemes && (
          <div className="card theme-grid">
            {OTHER_THEMES.map((theme) => (
              <button
                key={theme.id}
                type="button"
                className={`choice-tile${theme.id === activeThemeId ? " active" : ""}`}
                aria-pressed={theme.id === activeThemeId}
                onClick={() => onSelectTheme(theme.id)}
              >
                <span className="swatches">
                  {theme.swatches.map((hex) => (
                    <span key={hex} style={{ background: hex }} />
                  ))}
                </span>
                {theme.name}
              </button>
            ))}
          </div>
        )}

        <h2 className="section-title">Informazioni</h2>
        <div className="card grouped">
          <SettingRow icon={Lock} title="Privacy" description="I tuoi file restano sul PC.">
            {documentButton("privacy")}
          </SettingRow>
          <SettingRow
            icon={Scale}
            title="Licenza GPL-3.0"
            description="Software libero, senza garanzia. © 2026 Luis Stefano Pislaru (Shining126)"
          >
            <button type="button" className="btn-text" onClick={handleOpenSource}>
              Codice sorgente
            </button>
            {documentButton("license")}
          </SettingRow>
          <SettingRow
            icon={Library}
            title="Librerie di terze parti"
            description="Autori, copyright e licenze."
          >
            {documentButton("libraries")}
          </SettingRow>
        </div>
      </div>

      {openDocument && (
        <TextDialog title={openDocument.title} onClose={() => setDocumentId(null)}>
          <Suspense fallback={<p>Caricamento…</p>}>
            <openDocument.Content />
          </Suspense>
        </TextDialog>
      )}
    </div>
  );
};
