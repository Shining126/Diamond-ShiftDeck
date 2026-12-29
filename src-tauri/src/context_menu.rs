//! Right-click entries in File Explorer.
//!
//! The classic entries live in the registry of the current user (`HKCU`), need no administrator
//! rights and store the full path of the app. If the app is moved, [`follow_moved_app`] points
//! them to the new place the next time it starts.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

/// Where Windows keeps the per-user verbs of each file extension.
const ASSOCIATIONS: &str = r"Software\Classes\SystemFileAssociations";
const OPEN_VERB: &str = "01_DiamondShiftDeckOpen";
const CONVERT_VERB: &str = "02_DiamondShiftDeckConvert";
/// Names used by early builds, removed whenever the menu changes.
const LEGACY_VERBS: [&str; 2] = ["DiamondShiftDeckOpen", "DiamondShiftDeckConvert"];
const EXTENSIONS: [&str; 12] = [
    ".pdf", ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".tif", ".tiff", ".mp4", ".mov", ".mkv",
    ".webm",
];

#[derive(Debug, Clone, Serialize)]
pub struct ContextMenuStatus {
    /// Classic entries, under "Show more options" on Windows 11.
    registered: bool,
    win11_modern_registered: bool,
    /// The Windows 11 menu needs the scripts of the source repository and the Windows SDK.
    win11_modern_available: bool,
}

/// Registry path of an entry, relative to `ASSOCIATIONS`.
fn verb_key(ext: &str, verb: &str) -> String {
    format!(r"{ext}\shell\{verb}")
}

/// Writes one entry: its text, its icon and the command Explorer runs.
fn write_verb(root: &RegKey, ext: &str, verb: &str, text: &str, exe: &str, args: &str) -> io::Result<RegKey> {
    let (key, _) = root.create_subkey(verb_key(ext, verb))?;
    key.set_value("", &text)?;
    key.set_value("Icon", &format!("\"{exe}\",0"))?;
    let (command, _) = key.create_subkey("command")?;
    command.set_value("", &format!("\"{exe}\" {args}"))?;
    Ok(key)
}

/// Adds every classic entry, pointing to `exe`.
fn register(root: &RegKey, exe: &Path) -> io::Result<()> {
    unregister(root)?;
    let exe = exe.to_string_lossy();
    write_verb(root, ".pdf", OPEN_VERB, "Apri e annota con Diamond ShiftDeck", &exe, "\"%1\"")?;
    for ext in EXTENSIONS {
        let text = "Converti con Diamond ShiftDeck";
        let key = write_verb(root, ext, CONVERT_VERB, text, &exe, "--quick-convert \"%1\"")?;
        // Without this Windows hides the entry when more than 15 files are selected.
        key.set_value("MultiSelectModel", &"Player")?;
    }
    Ok(())
}

/// Removes every classic entry, current and legacy.
fn unregister(root: &RegKey) -> io::Result<()> {
    for ext in EXTENSIONS {
        for verb in [OPEN_VERB, CONVERT_VERB].into_iter().chain(LEGACY_VERBS) {
            match root.delete_subkey_all(verb_key(ext, verb)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
    }
    Ok(())
}

/// The executable the entries point to, or `None` if the menu is off.
fn registered_exe(root: &RegKey) -> Option<PathBuf> {
    let command: String = [CONVERT_VERB, LEGACY_VERBS[1]].into_iter().find_map(|verb| {
        root.open_subkey(format!(r"{}\command", verb_key(".pdf", verb))).ok()?.get_value("").ok()
    })?;
    // The command looks like: "C:\folder\app.exe" --quick-convert "%1"
    command.split('"').nth(1).map(PathBuf::from)
}

/// Points the menu to `exe` when the app it was made for no longer exists.
/// A menu that still works, for example that of another copy, is left alone.
fn repair(root: &RegKey, exe: &Path) -> io::Result<bool> {
    match registered_exe(root) {
        Some(registered) if !registered.exists() => register(root, exe).map(|_| true),
        _ => Ok(false),
    }
}

/// Opens the registry key that contains all the entries.
fn associations() -> io::Result<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER).create_subkey(ASSOCIATIONS).map(|(key, _)| key)
}

/// Keeps the menu working after the app was moved or renamed. Called at every start.
pub fn follow_moved_app() {
    if let Err(e) = associations().and_then(|root| repair(&root, &app_exe())) {
        eprintln!("Menu di Esplora file non aggiornato: {e}");
    }
}

/// Path of the app to put in the menu. Debug builds need the Vite server, so when one is
/// running the release build next to it is preferred.
fn app_exe() -> PathBuf {
    let current = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("diamond-shiftdeck.exe"));
    if cfg!(debug_assertions) {
        if let Some(target_dir) = current.parent().and_then(Path::parent) {
            let release = target_dir.join("release").join("diamond-shiftdeck.exe");
            if release.is_file() {
                return release;
            }
        }
    }
    current
}

/// Runs PowerShell without showing a console window.
fn powershell(args: &[&std::ffi::OsStr]) -> io::Result<bool> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("powershell.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
}

/// Asks Windows whether the package of the Windows 11 menu is installed.
fn is_win11_menu_registered() -> bool {
    const QUERY: &str = "if (Get-AppxPackage -Name DiamondShiftDeck.Shell -ErrorAction SilentlyContinue) { exit 0 } else { exit 1 }";
    powershell(&["-NoProfile".as_ref(), "-Command".as_ref(), QUERY.as_ref()]).unwrap_or(false)
}

/// Finds a script of the source repository. Only `target/<profile>/` builds have them.
fn repository_script(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let target = exe.parent()?.parent()?;
    if target.file_name()? != "target" {
        return None;
    }
    let script = target.parent()?.join("windows-shell").join(name);
    script.is_file().then_some(script)
}

/// Reads the current state from Windows.
fn status() -> ContextMenuStatus {
    ContextMenuStatus {
        registered: associations().is_ok_and(|root| registered_exe(&root).is_some()),
        win11_modern_registered: is_win11_menu_registered(),
        win11_modern_available: repository_script("register-win11-modern-menu.ps1").is_some(),
    }
}

/// Runs a menu command off the interface thread.
async fn in_background<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(job).await.map_err(|e| e.to_string())?
}

/// Tells the settings page which menus are on.
#[tauri::command]
pub async fn cmd_context_menu_status() -> Result<ContextMenuStatus, String> {
    in_background(|| Ok(status())).await
}

/// Turns the classic entries on or off.
#[tauri::command]
pub async fn cmd_set_context_menu(enabled: bool) -> Result<ContextMenuStatus, String> {
    in_background(move || {
        associations()
            .and_then(|root| if enabled { register(&root, &app_exe()) } else { unregister(&root) })
            .map_err(|e| e.to_string())?;
        Ok(status())
    })
    .await
}

/// Turns the Windows 11 menu on or off through the scripts in `windows-shell/`.
#[tauri::command]
pub async fn cmd_set_win11_modern_menu(enabled: bool) -> Result<ContextMenuStatus, String> {
    in_background(move || {
        let name = if enabled {
            "register-win11-modern-menu.ps1"
        } else {
            "unregister-win11-modern-menu.ps1"
        };
        let script = repository_script(name)
            .ok_or("Il menu di Windows 11 si gestisce solo dalla cartella del codice sorgente")?;
        let done = powershell(&[
            "-NoProfile".as_ref(),
            "-ExecutionPolicy".as_ref(),
            "Bypass".as_ref(),
            "-File".as_ref(),
            script.as_os_str(),
        ])
        .map_err(|e| e.to_string())?;
        if !done {
            return Err("Registrazione non completata. Controlla la richiesta di conferma di Windows".into());
        }
        Ok(status())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Works on a private registry key, so the real menu of the user is never touched.
    #[test]
    fn menu_follows_the_app_and_can_be_removed() {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let path = format!(r"Software\DiamondShiftDeckTest-{}", uuid::Uuid::new_v4());
        let (root, _) = hkcu.create_subkey(&path).unwrap();
        let folder = std::env::temp_dir().join(format!("menu è & 100% {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let (first, second) = (folder.join("prima.exe"), folder.join("seconda.exe"));
        std::fs::write(&first, "").unwrap();

        // Off by default, and starting the app never turns it on.
        assert!(!repair(&root, &first).unwrap());
        assert_eq!(registered_exe(&root), None);

        register(&root, &first).unwrap();
        assert_eq!(registered_exe(&root), Some(first.clone()));
        // Another copy does not steal a menu that works.
        assert!(!repair(&root, &second).unwrap());

        std::fs::rename(&first, &second).unwrap();
        assert!(repair(&root, &second).unwrap());
        for ext in EXTENSIONS {
            let key = root.open_subkey(format!(r"{}\command", verb_key(ext, CONVERT_VERB))).unwrap();
            let command: String = key.get_value("").unwrap();
            assert_eq!(command, format!("\"{}\" --quick-convert \"%1\"", second.display()));
        }

        unregister(&root).unwrap();
        assert_eq!(registered_exe(&root), None);
        hkcu.delete_subkey_all(&path).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
