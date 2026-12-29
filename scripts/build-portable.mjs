// Builds the portable app: one .exe that contains PDFium, FFmpeg and the license texts.
// Run `pnpm build:portable`. The result is target/portable/diamond-shiftdeck.exe.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const root = path.resolve(import.meta.dirname, "..");
const staging = path.join(root, "target", "portable-files");

// [name used by the code, source, path once unpacked]. {hash} becomes the start of the SHA-256.
const FILES = [
  ["pdfium.dll", "bin/pdfium.dll", "pdfium-{hash}.dll"],
  ["ffmpeg.exe", "bin/ffmpeg.exe", "ffmpeg-{hash}.exe"],
  ["LICENSE", "LICENSE", "licenses/LICENSE.txt"],
  ["NOTICE", "NOTICE", "licenses/NOTICE.txt"],
  ["PRIVACY", "PRIVACY.md", "licenses/PRIVACY.md"],
  ["THIRD_PARTY", "THIRD_PARTY_LICENSES.txt", "licenses/THIRD_PARTY_LICENSES.txt"],
  ["RUST", "licenses/rust-library.html", "licenses/rust-library.html"],
  ["PDFIUM_RUST", "licenses/pdfium/rust-library.html", "licenses/pdfium-rust-library.html"],
];

fs.mkdirSync(staging, { recursive: true });
const entries = FILES.map(([name, source, storedAs]) => {
  const content = fs.readFileSync(path.join(root, source));
  const hash = createHash("sha256").update(content).digest("hex").slice(0, 12);
  // The hash is in the file name, so an unchanged file is compressed only once.
  const packed = path.join(staging, `${name}-${hash}.br`);
  if (!fs.existsSync(packed)) {
    const compressed = zlib.brotliCompressSync(content, {
      params: {
        // Higher levels take 20 times longer to save 2%.
        [zlib.constants.BROTLI_PARAM_QUALITY]: 6,
        [zlib.constants.BROTLI_PARAM_LGWIN]: 24,
      },
    });
    fs.writeFileSync(`${packed}.tmp`, compressed);
    fs.renameSync(`${packed}.tmp`, packed);
  }
  return `    embedded::EmbeddedFile {
        name: ${JSON.stringify(name)},
        stored_as: ${JSON.stringify(storedAs.replace("{hash}", hash))},
        size: ${content.length},
        compressed: include_bytes!(${JSON.stringify(packed.replaceAll("\\", "/"))}),
    },`;
});

// A Rust expression that src-tauri/src/main.rs includes when the `portable` feature is on.
const list = path.join(staging, "files.rs");
fs.writeFileSync(list, `&[\n${entries.join("\n")}\n]\n`);

execFileSync(
  "cargo",
  ["build", "--locked", "--profile", "portable", "-p", "diamond-shiftdeck", "--features", "portable"],
  { cwd: root, stdio: "inherit", env: { ...process.env, SHIFTDECK_PORTABLE_FILES: list } }
);
