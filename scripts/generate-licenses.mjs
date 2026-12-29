// Collects the licenses of everything that ends up in the app.
// Run `pnpm run licenses` after changing dependencies. Writes:
//   THIRD_PARTY_LICENSES.txt         shipped with the installer
//   src/assets/third-party.json      shown in Impostazioni
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const read = (file) =>
  fs.readFileSync(file, "utf8").replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n").replace(/[ \t]+$/gm, "").trim();
const extra = (file) => read(path.join(root, "licenses", file));
const LICENSE_FILE = /^(un)?licen[sc]e|^copying|^copyright|^notice/i;

function licenseTexts(dir) {
  return fs
    .readdirSync(dir, { withFileTypes: true })
    .filter((f) => f.isFile() && LICENSE_FILE.test(f.name) && !f.name.endsWith(".spdx"))
    .map((f) => read(path.join(dir, f.name)));
}

// --- Components without a package manager ---
const pdfiumDir = path.join(root, "licenses", "pdfium");
const components = [
  {
    name: "PDFium",
    version: "162.0.8244.0",
    license: "BSD-3-Clause AND Apache-2.0",
    url: "https://pdfium.googlesource.com/pdfium/",
    texts: ["pdfium.txt", "pdfium-binaries.txt"].map((f) => extra(`pdfium/${f}`)),
  },
  ...fs
    .readdirSync(pdfiumDir)
    .filter((f) => !/^pdfium|^rust-library/.test(f))
    .map((f) => ({
      name: `${path.parse(f).name} (in PDFium)`,
      version: "",
      license: "vedi testo",
      url: "https://pdfium.googlesource.com/pdfium/",
      texts: [extra(`pdfium/${f}`)],
    })),
  {
    name: "Inter",
    version: "4.001",
    license: "OFL-1.1",
    url: "https://rsms.me/inter/",
    texts: [extra("extra/inter.txt")],
  },
  {
    name: "Microsoft WebView2 Loader",
    version: "",
    license: "BSD-3-Clause",
    url: "https://www.nuget.org/packages/Microsoft.Web.WebView2",
    texts: [extra("extra/webview2-loader.txt")],
  },
];

// --- Rust crates: normal dependencies of the shipped binaries, on Windows ---
const metadata = JSON.parse(
  execFileSync(
    "cargo",
    ["metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"],
    { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 }
  )
);
const packages = new Map(metadata.packages.map((p) => [p.id, p]));
const nodes = new Map(metadata.resolve.nodes.map((n) => [n.id, n]));
const reached = new Set();
const queue = [...metadata.workspace_members];
while (queue.length) {
  const id = queue.pop();
  if (reached.has(id)) continue;
  reached.add(id);
  for (const dep of nodes.get(id).deps) {
    if (dep.dep_kinds.some((k) => k.kind === null)) queue.push(dep.pkg);
  }
}
const crates = [...reached].map((id) => packages.get(id)).filter((p) => p.source);
const crateTexts = (name) => {
  const found = crates.find((p) => p.name === name);
  if (!found) throw new Error(`Crate di riferimento assente: ${name}`);
  return licenseTexts(path.dirname(found.manifest_path));
};
// Crates published without their license file: same text from the same project.
const MISSING = {
  "webview2-com": () => [extra("extra/webview2-rs.txt")],
  "webview2-com-sys": () => [extra("extra/webview2-rs.txt")],
  "webview2-com-macros": () => [extra("extra/webview2-rs.txt")],
  "alloc-stdlib": () => crateTexts("alloc-no-stdlib"),
  selectors: () => crateTexts("cssparser"),
};
for (const p of crates) {
  let texts = licenseTexts(path.dirname(p.manifest_path));
  if (!texts.length) texts = MISSING[p.name]?.() ?? [];
  components.push({
    name: p.name,
    version: p.version,
    license: p.license ?? "vedi testo",
    url: p.repository ?? `https://crates.io/crates/${p.name}`,
    authors: p.authors.map((a) => a.replace(/\s*<[^>]*>/, "")).filter(Boolean).join(", "),
    texts,
  });
}

// --- npm packages bundled in the interface ---
const npmSeen = new Set();
function addNpm(name, from) {
  let dir = from;
  while (!fs.existsSync(path.join(dir, "node_modules", name, "package.json"))) {
    const parent = path.dirname(dir);
    if (parent === dir) throw new Error(`Pacchetto npm non trovato: ${name}`);
    dir = parent;
  }
  dir = fs.realpathSync(path.join(dir, "node_modules", name));
  const pkg = JSON.parse(read(path.join(dir, "package.json")));
  if (npmSeen.has(pkg.name)) return;
  npmSeen.add(pkg.name);
  let texts = licenseTexts(dir);
  if (!texts.length && pkg.name.startsWith("@tauri-apps/")) {
    texts = licenseTexts(path.join(root, "node_modules", "@tauri-apps", "api"));
  }
  const url = typeof pkg.repository === "string" ? pkg.repository : pkg.repository?.url;
  components.push({
    name: pkg.name,
    version: pkg.version,
    license: pkg.license,
    url: (url ?? pkg.homepage ?? "").replace(/^git\+/, "").replace(/\.git$/, ""),
    texts,
  });
  for (const dep of Object.keys(pkg.dependencies ?? {})) addNpm(dep, dir);
}
const app = JSON.parse(read(path.join(root, "package.json")));
for (const name of Object.keys(app.dependencies)) addNpm(name, root);

const incomplete = components.filter((c) => !c.texts.length);
if (incomplete.length) {
  throw new Error(`Manca il testo della licenza di: ${incomplete.map((c) => c.name).join(", ")}`);
}

// --- Output: every distinct text once, referenced by number ---
components.sort((a, b) => a.name.localeCompare(b.name, "en", { sensitivity: "base" }));
const texts = [];
const index = new Map();
const list = components.map(({ texts: own, authors, ...c }) => ({
  ...c,
  ...(authors ? { authors } : {}),
  texts: own.map((text) => {
    if (!index.has(text)) index.set(text, texts.push(text) - 1);
    return index.get(text);
  }),
}));

fs.writeFileSync(
  path.join(root, "src", "assets", "third-party.json"),
  JSON.stringify({ components: list, texts }) + "\n"
);

const rule = "=".repeat(80);
fs.writeFileSync(
  path.join(root, "THIRD_PARTY_LICENSES.txt"),
  [
    "Diamond ShiftDeck - Licenze delle librerie di terze parti",
    "File generato da scripts/generate-licenses.mjs. Non modificarlo a mano.",
    "I testi delle librerie standard di Rust sono in licenses/rust-library.html e",
    "licenses/pdfium/rust-library.html.",
    "",
    ...list.map(
      (c) =>
        `- ${c.name} ${c.version}`.trimEnd() +
        ` | ${c.license} | ${c.url}` +
        (c.authors ? ` | ${c.authors}` : "") +
        ` | testi: ${c.texts.map((t) => `[${t + 1}]`).join(" ")}`
    ),
    ...texts.flatMap((text, i) => ["", rule, `[${i + 1}]`, rule, "", text]),
    "",
  ].join("\n")
);

const sysroot = execFileSync("rustc", ["--print", "sysroot"], { encoding: "utf8" }).trim();
fs.copyFileSync(
  path.join(sysroot, "share", "doc", "rust", "COPYRIGHT-library.html"),
  path.join(root, "licenses", "rust-library.html")
);
console.log(`${list.length} componenti, ${texts.length} testi di licenza distinti`);
