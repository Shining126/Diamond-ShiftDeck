<p align="center">
  <img src="src/assets/app-icon.svg" width="112" alt="Diamond ShiftDeck icon">
</p>

<h1 align="center">Diamond ShiftDeck</h1>

<p align="center">
  Read, annotate and sign PDFs. Convert PDFs, images and videos.<br>
  A Windows app that works on your PC: no account, no uploads, no tracking.
</p>

---

## 1. Download

Get the latest version from the [Releases page](https://github.com/Shining126/Diamond-ShiftDeck/releases/latest).

| File | Choose it if |
| --- | --- |
| **`Diamond-ShiftDeck-Setup.msi`** | You want a normal installation, with a Start menu entry. |
| **`Diamond-ShiftDeck-Portable.exe`** | You want a single file that runs from any folder or USB drive. |

Both contain the same app and everything it needs.

**Requirements:** 64-bit Windows 10 or 11 with Microsoft Edge WebView2, which is already part of Windows 11 and of updated Windows 10. The interface is in Italian.

**SmartScreen warning:** the files are not signed with a paid certificate, so Windows may show a warning the first time. Choose **More info**, then **Run anyway**. To check a download, compare its hash with `SHA256SUMS.txt` in the release:

```powershell
Get-FileHash .\Diamond-ShiftDeck-Portable.exe
```

## 2. What it does

### PDF

- **Read** with zoom from 40% to 300% and page thumbnails.
- **Annotate** with highlighter, pen, rectangles, arrows, text notes and pictures.
- **Sign** with a signature drawn once and reused.
- **Adjust** anything you placed: move it, resize it, recolor it or delete it until you save.
- **Organize pages**: reorder, rotate, extract, delete, or add a blank page anywhere.
- **Print**, unsaved changes included.

The original file changes only when you press **Salva** (Save). Every change can be undone until then. After saving, annotations are part of the PDF and can no longer be moved in the app.

### Conversion

| From | To |
| --- | --- |
| PDF | One merged PDF, separate PDFs, or PNG, JPG and WEBP images |
| PNG, JPG, WEBP, BMP, TIFF | PNG, JPG, WEBP or PDF |
| MP4, MOV, MKV, WEBM | Animated GIF, or PNG and JPG frames |

You can convert many files at once and choose quality, resolution and pages.

### File Explorer menu

Turn it on in **Impostazioni → Menu di Esplora file** (Settings). Right-click a file to open or convert it. On Windows 11 the entries are under **Show more options**.

If you move the app, open it once to update the menu.

### Keyboard shortcuts

| Keys | Action |
| --- | --- |
| `Ctrl+S` | Save |
| `Ctrl+P` | Print |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `Ctrl` + mouse wheel | Zoom |
| `Delete` | Delete the selected annotation |
| `Esc` | Deselect |

## 3. Updates

The app looks for a new version only when you press **Impostazioni → Controlla aggiornamenti**. If there is one, **Aggiorna** downloads it, verifies its SHA-256 hash and restarts the app:

- **Installed app:** runs the new `.msi`, which upgrades the installation. Windows asks for administrator permission.
- **Portable app:** the new `.exe` takes the place of the old one, in the same folder and with the same name, then deletes the old one.

If you have unsaved changes, the app asks before it installs the update.

## 4. Privacy

Your files never leave your PC. The only network requests are the update check and the update download, and both start only when you ask. Details are in [PRIVACY.md](PRIVACY.md) (in Italian).

The app keeps this data on your PC:

| Folder | Content |
| --- | --- |
| `%LOCALAPPDATA%\DiamondShiftDeck` | Saved signatures and, for the portable app, the unpacked components |
| `%LOCALAPPDATA%\com.diamond.shiftdeck` | Chosen theme and technical data of the window |

## 5. Uninstall

1. Turn off the File Explorer menu in the app settings.
2. Remove **Diamond ShiftDeck** from the Windows settings, or delete the portable `.exe`.
3. Delete the two folders above if you also want to remove your data.

## 6. License

Copyright © 2026 Luis Stefano Pislaru (Shining126).

Diamond ShiftDeck is free software under the [GNU General Public License v3.0 only](LICENSE), without any warranty. The components it includes, with their authors and licenses, are listed in [NOTICE](NOTICE) and [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
