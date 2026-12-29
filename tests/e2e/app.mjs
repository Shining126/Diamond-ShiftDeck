// Starts the real app and drives its window through the WebView2 debugging port.
import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Repeats `probe` until it returns something truthy. */
export async function until(what, probe, seconds = 30) {
  const end = Date.now() + seconds * 1000;
  for (;;) {
    const value = await probe();
    if (value) return value;
    if (Date.now() > end) throw new Error(`Timed out: ${what}`);
    await sleep(200);
  }
}

/** Prints the result of a check. Failures are visible on the GitHub run page. */
export function check(name, ok, detail = "") {
  if (ok) return console.log(`ok    ${name}`);
  console.log(`${process.env.CI ? "::error::" : "FAIL  "}${name} ${detail}`);
  process.exitCode = 1;
}

/** Runs the test and reports an unexpected error the same way as a failed check. */
export async function run(test) {
  try {
    await test();
  } catch (error) {
    check("test completed", false, error.message);
  }
  process.exit();
}

/** Temporary folder with characters that usually break paths. */
export function awkwardFolder() {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), "shiftdeck-"));
  const dir = path.join(base, "Più file & 100% (prova) 文件");
  fs.mkdirSync(dir);
  return dir;
}

/** Separate user data, so the test neither sees nor changes the data of the real user. */
export function isolatedEnv(dir, port) {
  return {
    ...process.env,
    LOCALAPPDATA: path.join(dir, "local"),
    WEBVIEW2_USER_DATA_FOLDER: path.join(dir, "webview"),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
  };
}

/** Connects to the window of an app started with `port`. */
export async function connect(port) {
  const page = await until("the window opens", async () => {
    try {
      const pages = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      return pages.find((p) => p.type === "page" && p.url.includes("tauri.localhost"));
    } catch {
      return null;
    }
  });
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => Object.assign(socket, { onopen: resolve, onerror: reject }));
  let lastId = 0;
  const pending = new Map();
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    pending.get(message.id)?.(message.result);
  };
  /** Evaluates JavaScript inside the app. */
  const js = async (expression) => {
    const id = ++lastId;
    const result = await new Promise((resolve) => {
      pending.set(id, resolve);
      const params = { expression, awaitPromise: true, returnByValue: true };
      socket.send(JSON.stringify({ id, method: "Runtime.evaluate", params }));
    });
    if (result.exceptionDetails) {
      throw new Error(String(result.exceptionDetails.exception?.description ?? result.exceptionDetails.exception?.value));
    }
    return result.result.value;
  };
  const invoke = (command, args = {}) =>
    js(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`);
  /** Clicks the visible button with this text, waiting for it to appear. */
  const click = (label) =>
    until(`button "${label}"`, () =>
      js(`(() => {
        const button = [...document.querySelectorAll("button")].find(
          (b) => b.offsetParent && !b.disabled && b.textContent.trim() === ${JSON.stringify(label)});
        button?.click();
        return !!button;
      })()`)
    );
  await until("the interface loads", () => js("document.querySelectorAll('button').length > 2"));
  return { js, invoke, click };
}

/**
 * GitHub runs everything as administrator, and there WebView2 ignores the debugging port set in
 * the environment. A system policy works, and is acceptable on a machine that is then discarded.
 */
function allowDebugging(port) {
  if (!process.env.GITHUB_ACTIONS) return;
  execFileSync("reg", [
    "add", "HKLM\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments",
    "/v", "*", "/t", "REG_SZ", "/d", `--remote-debugging-port=${port}`, "/f",
  ], { stdio: "ignore" });
}

/** Starts the app and waits for its window. */
export async function launch(exe, args, dir, port) {
  allowDebugging(port);
  const child = spawn(exe, args, { env: isolatedEnv(dir, port), stdio: "ignore" });
  await new Promise((resolve, reject) => child.once("spawn", resolve).once("error", reject));
  return { child, ...(await connect(port)) };
}

/** Closes an app and its WebView2 processes. */
export function stop(pid) {
  try {
    execFileSync("taskkill", ["/PID", String(pid), "/T", "/F"], { stdio: "ignore" });
  } catch {
    // Already closed.
  }
}
