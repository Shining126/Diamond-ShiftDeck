/** Prints the PDF as shown, unsaved edits included, through the Windows print dialog. */
import { printClose, printOpen, printPage, type PdfEdits } from "../../lib/tauri";

/** Long documents use a lower resolution to keep memory under control. */
const dpiFor = (pages: number) => (pages > 150 ? 120 : pages > 40 ? 150 : 200);

export async function printPdf(
  path: string,
  edits: PdfEdits,
  sizes: { width: number; height: number }[],
  onProgress: (page: number, total: number) => void
): Promise<void> {
  const root = document.createElement("div");
  root.id = "print-root";
  const style = document.createElement("style");
  const urls: string[] = [];
  try {
    const total = await printOpen(path, edits);
    try {
      // Each page keeps its own paper size.
      style.textContent = sizes
        .map(
          ({ width, height }, i) =>
            `@page p${i} { size: ${width}pt ${height}pt; margin: 0 } #print-root .p${i} { page: p${i}; width: ${width}pt; height: ${height}pt }`
        )
        .join("\n");
      for (let i = 0; i < total; i++) {
        onProgress(i + 1, total);
        const url = URL.createObjectURL(await printPage(i + 1, dpiFor(total)));
        urls.push(url);
        const img = new Image();
        img.className = `p${i}`;
        img.src = url;
        await img.decode();
        root.append(img);
      }
    } finally {
      await printClose();
    }
    document.head.append(style);
    document.body.append(root);
    await new Promise<void>((resolve) => {
      window.addEventListener("afterprint", () => resolve(), { once: true });
      window.print();
    });
  } finally {
    root.remove();
    style.remove();
    urls.forEach((url) => URL.revokeObjectURL(url));
  }
}
