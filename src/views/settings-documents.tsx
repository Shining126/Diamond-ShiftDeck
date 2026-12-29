/** Documents shown in Impostazioni. Loaded on demand because the license texts are large. */
import React, { useState } from "react";
import gpl from "../../LICENSE?raw";
import privacy from "../../PRIVACY.md?raw";
import { openLicenses } from "../lib/tauri";
import thirdParty from "../assets/third-party.json";

/** Renders the headings, lists and paragraphs PRIVACY.md is made of. */
export const PrivacyDocument: React.FC = () => (
  <>
    {privacy
      .split(/\r?\n/)
      .filter((line) => line.trim() && !line.startsWith("# "))
      .map((line, i) => {
        if (line.startsWith("## ")) return <h3 key={i}>{line.slice(3)}</h3>;
        if (line.startsWith("- ")) return <p key={i} className="bullet">{line.slice(2)}</p>;
        return <p key={i}>{line}</p>;
      })}
  </>
);

/** License of the app, with the full GPL text. */
export const LicenseDocument: React.FC = () => (
  <>
    <p>Diamond ShiftDeck. Copyright © 2026 Luis Stefano Pislaru (Shining126).</p>
    <p>
      È software libero, distribuito con licenza GNU General Public License versione 3
      (GPL-3.0-only). Puoi usarlo, studiarlo, modificarlo e ridistribuirlo alle condizioni della
      licenza. Il codice sorgente è su github.com/Shining126/Diamond-ShiftDeck.
    </p>
    <p>
      Il programma è fornito senza alcuna garanzia, neppure implicita, di commerciabilità o di
      idoneità a uno scopo particolare. Il testo che vale legalmente è quello inglese qui sotto.
    </p>
    <pre>{gpl}</pre>
  </>
);

/** Searchable list of the included libraries and their licenses. */
export const LibrariesDocument: React.FC = () => {
  const [query, setQuery] = useState("");
  const [openName, setOpenName] = useState<string | null>(null);
  const shown = thirdParty.components.filter((c) =>
    c.name.toLowerCase().includes(query.trim().toLowerCase())
  );
  return (
    <>
      <p>
        L'app include {thirdParty.components.length} componenti di terze parti. Scegline uno per
        leggere copyright e licenza. Le conversioni video usano FFmpeg, un programma separato con
        licenza GPL versione 3 o successiva, © 2000-2026 the FFmpeg developers. Il
        suo codice sorgente è su github.com/FFmpeg/FFmpeg/commit/d32b387f2b.
      </p>
      <button type="button" className="btn-pill" onClick={() => void openLicenses().catch(() => {})}>
        Apri la cartella delle licenze
      </button>
      <input
        type="text"
        className="field"
        placeholder="Cerca una libreria"
        aria-label="Cerca una libreria"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      {shown.map((c) => {
        const id = `${c.name} ${c.version}`.trim();
        const open = openName === id;
        return (
          <div key={id} className="library">
            <button
              type="button"
              className="library-row"
              aria-expanded={open}
              onClick={() => setOpenName(open ? null : id)}
            >
              <span className="row-title">{id}</span>
              <span className="row-sub">{c.license}</span>
            </button>
            {open && (
              <>
                <p>{c.url}</p>
                {"authors" in c && <p>Autori: {c.authors}</p>}
                {c.texts.map((t) => (
                  <pre key={t}>{thirdParty.texts[t]}</pre>
                ))}
              </>
            )}
          </div>
        );
      })}
    </>
  );
};
