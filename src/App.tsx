/**
 * Root shell for Diamond ShiftDeck:
 * - Applies the persisted theme, or follows Windows when the choice is "system".
 * - Keeps the viewer and the converter mounted, so switching tab never discards their work.
 * - Routes initial launch arguments and live Windows Named Pipe handoffs between
 *   ViewerView, QuickConvertView (full or compact single-purpose mode), and SettingsView.
 */
import React, { useCallback, useEffect, useRef, useState } from "react";
import { FloatingNav, type AppTab } from "./components/FloatingNav";
import { TopToast, type ToastMessage } from "./components/TopToast";
import {
  getLaunchContext,
  listenIncomingPaths,
  type BatchTargetFormat,
  type LaunchContext,
} from "./lib/tauri";
import { SYSTEM_THEME_ID, watchTheme } from "./theme/themes";
import { QuickConvertView } from "./views/QuickConvertView";
import { SettingsView } from "./views/SettingsView";
import { ViewerView } from "./views/ViewerView";

const THEME_STORAGE_KEY = "diamond_shiftdeck_theme_id";

/** The whole window: toast, the three tabs and the navigation bar. */
export const App: React.FC = () => {
  const [themeId, setThemeId] = useState<string>(
    () => localStorage.getItem(THEME_STORAGE_KEY) ?? SYSTEM_THEME_ID
  );
  const [tab, setTab] = useState<AppTab>("viewer");
  const [compactQuickConvert, setCompactQuickConvert] = useState(false);
  const [openRequest, setOpenRequest] = useState<{ path: string } | null>(null);
  const [convertPaths, setConvertPaths] = useState<string[]>([]);
  const [targetRequest, setTargetRequest] = useState<{ target: BatchTargetFormat } | null>(null);
  const [launchCtx, setLaunchCtx] = useState<LaunchContext>({
    version: "",
    portable: false,
    mode: "viewer",
    paths: [],
    pdfium_ready: true,
    ffmpeg_ready: true,
  });
  const [toast, setToast] = useState<ToastMessage | null>(null);
  const toastTimerRef = useRef<number | null>(null);

  const notify = useCallback(
    (text: string, tone: "info" | "positive" | "negative" = "info") => {
      if (toastTimerRef.current) window.clearTimeout(toastTimerRef.current);
      setToast({ id: Date.now(), text, tone });
      toastTimerRef.current = window.setTimeout(() => setToast(null), 2400);
    },
    []
  );

  useEffect(() => {
    localStorage.setItem(THEME_STORAGE_KEY, themeId);
    return watchTheme(themeId);
  }, [themeId]);

  useEffect(() => {
    let active = true;
    void getLaunchContext().then((ctx) => {
      if (!active) return;
      setLaunchCtx(ctx);
      if (ctx.mode === "quick-convert") {
        setCompactQuickConvert(true);
        setTab("convert");
        setConvertPaths(ctx.paths);
        if (ctx.initial_target) setTargetRequest({ target: ctx.initial_target });
      } else if (ctx.paths.length > 0) {
        const first = ctx.paths[0];
        if (first.toLowerCase().endsWith(".pdf") && ctx.paths.length === 1) {
          setOpenRequest({ path: first });
          setTab("viewer");
        } else {
          setConvertPaths(ctx.paths);
          setTab("convert");
        }
      }
    });

    let unlisten: (() => void) | undefined;
    void listenIncomingPaths((incoming) => {
      if (incoming.mode === "quick-convert" || incoming.mode === "split-pdf") {
        setConvertPaths((prev) => Array.from(new Set([...prev, ...incoming.paths])));
        if (incoming.mode === "split-pdf") setTargetRequest({ target: "separate_pdfs" });
        setTab("convert");
        notify(`${incoming.paths.length} file aggiunti alla coda`, "info");
      } else if (incoming.paths.length > 0) {
        const first = incoming.paths[0];
        if (first.toLowerCase().endsWith(".pdf")) {
          setOpenRequest({ path: first });
          setTab("viewer");
        } else {
          setConvertPaths((prev) => Array.from(new Set([...prev, ...incoming.paths])));
          setTab("convert");
        }
      }
    }).then((fn) => {
      unlisten = fn;
    });

    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, [notify]);

  return (
    <div style={{ height: "100%", display: "flex", flexDirection: "column" }}>
      <TopToast toast={toast} />

      <main style={{ flex: 1, minHeight: 0 }}>
        <div className="tab-panel" hidden={tab !== "viewer"}>
          <ViewerView
            active={tab === "viewer"}
            openRequest={openRequest}
            onNotify={notify}
            onSendToConvert={(paths) => {
              setConvertPaths((prev) => Array.from(new Set([...prev, ...paths])));
              setTab("convert");
            }}
          />
        </div>

        <div className="tab-panel" hidden={tab !== "convert"}>
          <QuickConvertView
            paths={convertPaths}
            targetRequest={targetRequest}
            compactMode={compactQuickConvert}
            onUpdatePaths={setConvertPaths}
            onNotify={notify}
          />
        </div>

        {tab === "settings" && (
          <SettingsView
            activeThemeId={themeId}
            onSelectTheme={setThemeId}
            launchCtx={launchCtx}
            onNotify={notify}
          />
        )}
      </main>

      {!compactQuickConvert && (
        <FloatingNav
          active={tab}
          onChange={setTab}
          convertBadgeCount={convertPaths.length}
        />
      )}
    </div>
  );
};
