// Checks that a finished build works on its own, from any folder.
// Usage: node tests/e2e/smoke.mjs <app.exe> <portable|installed> [--menu]
// --menu also turns the File Explorer menu on and off: it changes the registry of the current
// user, so it is meant for the disposable machines of GitHub Actions.
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { awkwardFolder, check, isolatedEnv, launch, run, stop, until } from "./app.mjs";

const [exePath, kind, menuFlag] = process.argv.slice(2);
// Absolute, because the app is also started from other folders.
const exe = path.resolve(exePath);
const root = path.resolve(import.meta.dirname, "..", "..");
const { version } = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"));
const portable = kind === "portable";

/** The smallest useful PDF: one page with a line of text. */
function samplePdf() {
  const text = "BT /F1 24 Tf 40 100 Td (Diamond ShiftDeck) Tj ET";
  const objects = [
    "<</Type/Catalog/Pages 2 0 R>>",
    "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>",
    `<</Length ${text.length}>>stream\n${text}\nendstream`,
    "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
  ];
  let pdf = "%PDF-1.4\n";
  const offsets = objects.map((body, i) => {
    const offset = pdf.length;
    pdf += `${i + 1} 0 obj${body}endobj\n`;
    return String(offset).padStart(10, "0") + " 00000 n \n";
  });
  const start = pdf.length;
  return `${pdf}xref\n0 6\n0000000000 65535 f \n${offsets.join("")}trailer<</Size 6/Root 1 0 R>>\nstartxref\n${start}\n%%EOF`;
}

/** The command the menu runs for `ext`, read as Windows does. */
const menuCommand = (ext) =>
  spawnSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-Command",
      `[Console]::OutputEncoding = [Text.Encoding]::UTF8; (Get-Item 'HKCU:\\Software\\Classes\\SystemFileAssociations\\${ext}\\shell\\02_DiamondShiftDeckConvert\\command' -ErrorAction SilentlyContinue).GetValue('')`,
    ],
    { encoding: "utf8" }
  ).stdout.trim();

await run(async () => {
  const dir = awkwardFolder();
  const env = isolatedEnv(dir, 9411);
  // The portable app must need nothing but itself. The installed one is a folder, tried both
  // where it is and copied elsewhere.
  let app = path.join(dir, "app copiata", path.basename(exe));
  if (portable) {
    fs.mkdirSync(path.dirname(app));
    fs.copyFileSync(exe, app);
  } else {
    fs.cpSync(path.dirname(exe), path.dirname(app), { recursive: true });
  }

  const pdf = path.join(dir, "documento è.pdf");
  const video = path.join(dir, "video è.mp4");
  fs.writeFileSync(pdf, samplePdf());
  execFileSync(path.join(root, "bin", "ffmpeg.exe"), [
    "-v", "error", "-f", "lavfi", "-i", "testsrc=duration=1:size=160x120:rate=10", "-y", video,
  ]);
  const created = (ext) => fs.readdirSync(dir, { recursive: true }).some((f) => f.endsWith(ext));
  for (const candidate of new Set([exe, app])) {
    const place = candidate === exe ? "original folder" : "copied elsewhere";
    // Started from another folder, as File Explorer does.
    const convert = (to, file) =>
      spawnSync(candidate, ["--headless", "--to", to, file], { env, cwd: "C:\\", timeout: 60_000 });
    for (const [to, file, what] of [["png", pdf, "PDF to PNG"], ["gif", video, "video to GIF"]]) {
      convert(to, file);
      check(`${what}, ${place}`, created(`.${to}`));
      for (const f of fs.readdirSync(dir)) if (f.endsWith(`.${to}`)) fs.rmSync(path.join(dir, f));
    }
  }

  const opened = await launch(app, [pdf], dir, 9411);
  const context = await opened.invoke("get_launch_context");
  check("version", context.version === version, context.version);
  check("kind of build", context.portable === portable);
  check("PDFium and FFmpeg found", context.pdfium_ready && context.ffmpeg_ready);
  await until("the PDF is shown", () => opened.js("!!document.querySelector('.page-surface img')?.naturalWidth"));
  check("opens a PDF passed by File Explorer", true);

  if (menuFlag === "--menu") {
    await opened.invoke("cmd_set_context_menu", { enabled: true });
    check("menu points to the app", menuCommand(".png").includes(app), menuCommand(".png"));
    stop(opened.child.pid);

    // The folder is moved: the menu must follow at the next start.
    const moved = path.join(dir, "app spostata", path.basename(app));
    await until("the app closes", () => {
      try {
        fs.renameSync(path.dirname(app), path.dirname(moved));
        return true;
      } catch {
        return false;
      }
    });
    app = moved;
    const again = await launch(app, [], dir, 9412);
    await until("the menu follows the app", () => menuCommand(".mp4").includes(app));
    check("menu follows the moved app", true);
    stop(again.child.pid);

    // Runs exactly what Explorer would run.
    const image = path.join(dir, "foto è.png");
    execFileSync(path.join(root, "bin", "ffmpeg.exe"), [
      "-v", "error", "-f", "lavfi", "-i", "testsrc=size=80x60", "-frames:v", "1", "-y", image,
    ]);
    const args = [...menuCommand(".png").matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2]);
    const fromMenu = await launch(args[0], args.slice(1).map((a) => a.replace("%1", image)), dir, 9413);
    const menuContext = await fromMenu.invoke("get_launch_context");
    check(
      "menu opens the quick conversion with the file",
      menuContext.mode === "quick-convert" && menuContext.paths[0] === image,
      JSON.stringify(menuContext)
    );
    await fromMenu.invoke("cmd_set_context_menu", { enabled: false });
    check("menu removed", menuCommand(".png") === "" && menuCommand(".mp4") === "");
    stop(fromMenu.child.pid);
  } else {
    stop(opened.child.pid);
  }
});
