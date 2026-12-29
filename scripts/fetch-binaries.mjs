// Downloads PDFium and FFmpeg into bin/, where every build expects them.
// Run `pnpm fetch:binaries` once after cloning. Files already in place are not downloaded again.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const bin = path.resolve(import.meta.dirname, "..", "bin");

// `sha256` is the hash of the extracted file: a different build is always refused.
const BINARIES = [
  {
    file: "pdfium.dll",
    sha256: "f8cea576810eeec19bb58c26a9119759c50d9e418d6be39057e6b1437ef7f760",
    url: "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8244/pdfium-win-x64.tgz",
    entry: "bin/pdfium.dll",
  },
  {
    file: "ffmpeg.exe",
    sha256: "05f4251bce9293c2ab492cb17ca7724a0ffd0d06c881ba2ee83b82a89c2fc740",
    url: "https://github.com/GyanD/codexffmpeg/releases/download/9.0/ffmpeg-9.0-full_build.zip",
    entry: "ffmpeg-9.0-full_build/bin/ffmpeg.exe",
  },
];

const sha256 = (file) => createHash("sha256").update(fs.readFileSync(file)).digest("hex");
// The tar included in Windows also opens .zip files, unlike the one of Git Bash.
const tar = path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");

fs.mkdirSync(bin, { recursive: true });
for (const { file, sha256: expected, url, entry } of BINARIES) {
  const target = path.join(bin, file);
  if (fs.existsSync(target) && sha256(target) === expected) {
    console.log(`${file}: already in place`);
    continue;
  }
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "shiftdeck-"));
  try {
    console.log(`${file}: downloading ${url}`);
    const response = await fetch(url);
    if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
    const archive = path.join(dir, "archive");
    fs.writeFileSync(archive, Buffer.from(await response.arrayBuffer()));
    execFileSync(tar, ["-xf", archive, "-C", dir, entry]);
    const extracted = path.join(dir, entry);
    const actual = sha256(extracted);
    if (actual !== expected) throw new Error(`${file}: unexpected SHA-256 ${actual}`);
    fs.copyFileSync(extracted, target);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}
