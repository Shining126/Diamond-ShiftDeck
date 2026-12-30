// Updates an old build to a new one through the interface, against a local copy of GitHub.
// Both builds are made with SHIFTDECK_RELEASES_URL=http://127.0.0.1:8765; the new one has
// version 9.9.9 (TAURI_CONFIG='{"version":"9.9.9"}').
// Usage: node tests/e2e/update.mjs <portable|installed> <old.exe> <new.exe|new.msi>
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { awkwardFolder, check, connect, launch, run, stop, until } from "./app.mjs";

const [kind, oldPath, newFile] = process.argv.slice(2);
const oldExe = path.resolve(oldPath);
const portable = kind === "portable";
const asset = portable ? "Diamond-ShiftDeck-Portable.exe" : "Diamond-ShiftDeck-Setup.msi";
const content = fs.readFileSync(newFile);
const hashOf = (data) => createHash("sha256").update(data).digest("hex");
const powershell = (command) =>
  spawnSync("powershell.exe", ["-NoProfile", "-Command", command], { encoding: "utf8" }).stdout.trim();

let checksum = "0".repeat(64); // Wrong on purpose for the first attempt.
const server = http.createServer((request, response) => {
  const files = {
    "/latest/download/version.json": JSON.stringify({
      version: "9.9.9",
      changelog: [{ version: "9.9.9", date: "2030-01-01", changes: ["Prova"] }],
    }),
    "/download/v9.9.9/SHA256SUMS.txt": () => `${checksum}  ${asset}\n`,
    [`/download/v9.9.9/${asset}`]: content,
  };
  const file = files[request.url];
  if (!file) return response.writeHead(404).end();
  const body = Buffer.from(typeof file === "function" ? file() : file);
  response.writeHead(200, { "Content-Length": body.length }).end(body);
});

await run(async () => {
  await new Promise((resolve) => server.listen(8765, "127.0.0.1", resolve));
  const dir = awkwardFolder();
  let app = oldExe;
  if (portable) {
    app = path.join(dir, "Il mio PDF.exe");
    fs.copyFileSync(oldExe, app);
  }
  const before = hashOf(fs.readFileSync(app));

  const old = await launch(app, [], dir, 9421);
  await old.click("Impostazioni");
  await old.click("Controlla aggiornamenti");
  await old.click("Aggiorna");
  await until("the damaged download is refused", () => old.js("document.body.innerText.includes('danneggiato')"), 60);
  check("a file with the wrong hash is refused", hashOf(fs.readFileSync(app)) === before);
  check("nothing is left behind", !fs.existsSync(`${app}.new`));

  checksum = hashOf(content);
  const closed = new Promise((resolve) => old.child.once("exit", resolve));
  await old.click("Aggiorna");
  await Promise.race([
    closed,
    new Promise((_, reject) => setTimeout(() => reject(new Error("the old app did not close")), 90_000).unref()),
  ]);
  check("the old app closes", true);

  if (portable) {
    const updated = await connect(9421);
    const context = await updated.invoke("get_launch_context");
    check("the new version opens", context.version === "9.9.9", context.version);
    check("it took the place of the old one", hashOf(fs.readFileSync(app)) === checksum);
    await until("the old version is deleted", () => !fs.existsSync(`${app}.old`));
    check("the old version is deleted", fs.readdirSync(dir).filter((f) => f.includes(".exe")).length === 1);
  } else {
    const installed = () => powershell(`(Get-Item '${app}').VersionInfo.ProductVersion`);
    await until("the installer replaces the app", () => installed().startsWith("9.9.9"), 180);
    // Windows registers the new version, and removes the old one, after copying the files.
    const entries = () =>
      powershell(
        "(Get-ItemProperty HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\* | Where-Object DisplayName -eq 'Diamond ShiftDeck').DisplayVersion"
      );
    await until("only the new version is installed", () => entries() === "9.9.9", 120);
    check("only the new version is installed", true);
    await until("the new version opens", () => powershell("(Get-Process diamond-shiftdeck -ErrorAction Ignore).Id"), 60);
    check("the new version opens", true);
  }
  for (const pid of powershell(`(Get-Process | Where-Object Path -eq '${app}').Id`).split(/\s+/)) if (pid) stop(pid);
});
