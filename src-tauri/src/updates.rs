//! Updates from GitHub Releases.
//!
//! These are the only network requests the app makes, and only when the user asks:
//! 1. **Check**: reads `version.json` from the latest release.
//! 2. **Install**: downloads the new version, compares it with the published SHA-256 and
//!    replaces the app, in one of two ways:
//!    - installed app: runs the `.msi`, which upgrades the existing installation;
//!    - portable app: puts the new `.exe` in the place of the old one, starts it, and the new
//!      one deletes the old one.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use shiftdeck_core::embedded::app_data_dir;
use tauri::{AppHandle, Emitter};

const SOURCE_URL: &str = "https://github.com/Shining126/Diamond-ShiftDeck";
/// Address of the releases. Only the automated update test builds the app with another one.
const RELEASES_URL: &str = match option_env!("SHIFTDECK_RELEASES_URL") {
    Some(url) => url,
    None => "https://github.com/Shining126/Diamond-ShiftDeck/releases",
};
const PORTABLE: bool = cfg!(feature = "portable");
/// Names of the files in each release. They have no version, so links and shortcuts stay valid.
const ASSET: &str = if PORTABLE {
    "Diamond-ShiftDeck-Portable.exe"
} else {
    "Diamond-ShiftDeck-Setup.msi"
};
const CHECKSUMS: &str = "SHA256SUMS.txt";
const MAX_TEXT_BYTES: u64 = 512 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    version: String,
    date: String,
    changes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct VersionFile {
    version: String,
    changelog: Vec<Release>,
}

#[derive(Debug, Serialize)]
pub struct UpdateStatus {
    available: bool,
    latest: String,
    changelog: Vec<Release>,
}

/// Compares the published `version.json` with the running version.
fn compare(json: &str, current: &Version) -> Result<UpdateStatus, String> {
    let invalid = || "Il file version.json su GitHub non è valido".to_string();
    let file: VersionFile = serde_json::from_str(json).map_err(|_| invalid())?;
    let latest = Version::parse(&file.version).map_err(|_| invalid())?;
    Ok(UpdateStatus {
        available: latest > *current,
        latest: latest.to_string(),
        changelog: file.changelog,
    })
}

/// Opens a connection. Certificates are verified by Windows.
fn request(url: &str, timeout: Duration) -> Result<ureq::Body, String> {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(RELEASES_URL.starts_with("https://"))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(timeout))
            .user_agent("Diamond-ShiftDeck")
            .tls_config(tls)
            .build(),
    );
    agent.get(url).call().map(|response| response.into_body()).map_err(|e| match e {
        ureq::Error::StatusCode(404) => "Nessuna versione pubblicata su GitHub".to_string(),
        ureq::Error::StatusCode(code) => format!("GitHub ha risposto con l'errore {code}"),
        _ => "GitHub non è raggiungibile. Controlla la connessione e riprova".to_string(),
    })
}

/// Reads a small text file.
fn download_text(url: &str) -> Result<String, String> {
    request(url, Duration::from_secs(15))?
        .with_config()
        .limit(MAX_TEXT_BYTES)
        .read_to_string()
        .map_err(|_| "Risposta di GitHub non leggibile".to_string())
}

/// Saves `url` to `target`, reporting the percentage, and returns the SHA-256 of the content.
fn download_file(url: &str, target: &Path, on_percent: impl Fn(u64)) -> Result<String, String> {
    let failed = |_| "Download interrotto. Riprova".to_string();
    let mut body = request(url, Duration::from_secs(60 * 60))?;
    let total = body.content_length().unwrap_or(0);
    let mut reader = body.with_config().limit(MAX_DOWNLOAD_BYTES).reader();
    let mut file = File::create(target)
        .map_err(|_| "Impossibile scrivere nella cartella dell'app. Spostala e riprova".to_string())?;

    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let (mut done, mut shown) = (0u64, u64::MAX);
    loop {
        let read = reader.read(&mut buffer).map_err(failed)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(|_| "Spazio su disco insufficiente".to_string())?;
        done += read as u64;
        let percent = (done * 100).checked_div(total).unwrap_or(0).min(100);
        if percent != shown {
            shown = percent;
            on_percent(percent);
        }
    }
    file.sync_all().map_err(failed)?;
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Reads the hash of `asset` from a `SHA256SUMS.txt` file (`<hash>  <name>` on each line).
fn expected_hash(checksums: &str, asset: &str) -> Option<String> {
    checksums.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == asset).then(|| hash.to_ascii_lowercase())
    })
}

/// `app.exe` -> `app.exe.old`
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Puts `new` in the place of `exe`. Windows does not allow deleting a running program, but it
/// does allow renaming it: the old one steps aside as `.old`, and the path stays the same, so
/// shortcuts and the File Explorer menu keep working.
fn swap_executable(exe: &Path, new: &Path) -> std::io::Result<()> {
    let old = with_suffix(exe, ".old");
    if old.exists() {
        fs::remove_file(&old)?;
    }
    fs::rename(exe, &old)?;
    // Without the new one, the old one goes back to its place.
    fs::rename(new, exe).inspect_err(|_| {
        let _ = fs::rename(&old, exe);
    })
}

/// Folder where the installer is downloaded.
fn installer_dir() -> PathBuf {
    app_data_dir().join("updates")
}

/// Deletes what the last update left behind. Called at every start.
pub fn clean_up() {
    thread::spawn(|| {
        if !PORTABLE {
            // Windows Installer may still be reading the file, so it is worth trying for a while.
            return delete_when_possible(|| fs::remove_dir_all(installer_dir()));
        }
        let Ok(exe) = std::env::current_exe() else { return };
        // Downloaded but never installed.
        let _ = fs::remove_file(with_suffix(&exe, ".new"));
        // The previous version may still be closing.
        delete_when_possible(|| fs::remove_file(with_suffix(&exe, ".old")));
    });
}

/// Repeats `delete` for up to 30 seconds, until it works or there is nothing left to delete.
fn delete_when_possible(delete: impl Fn() -> std::io::Result<()>) {
    for _ in 0..60 {
        match delete() {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                thread::sleep(Duration::from_millis(500));
            }
            _ => return,
        }
    }
}

/// Downloads the version to install and checks that it is exactly the published one.
fn download_update(app: &AppHandle, version: &str, target: &Path) -> Result<(), String> {
    let release = format!("{RELEASES_URL}/download/v{version}");
    let expected = expected_hash(&download_text(&format!("{release}/{CHECKSUMS}"))?, ASSET)
        .ok_or("La versione su GitHub è incompleta. Riprova più tardi")?;
    let actual = download_file(&format!("{release}/{ASSET}"), target, |percent| {
        let _ = app.emit("shiftdeck://update-progress", percent);
    })?;
    if actual != expected {
        return Err("Il file scaricato è danneggiato. Riprova".into());
    }
    Ok(())
}

/// Where the new version is saved until it is installed.
fn download_target() -> Result<PathBuf, String> {
    if PORTABLE {
        // Same folder as the app, so replacing it is a simple rename.
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        return Ok(with_suffix(&exe, ".new"));
    }
    let dir = installer_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(ASSET))
}

/// Replaces the portable app and starts the new version.
fn install_portable(new: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    swap_executable(&exe, new).map_err(|e| format!("Impossibile sostituire l'app: {e}"))?;
    Command::new(&exe).spawn().map(|_| ()).map_err(|e| {
        // The new version does not start: go back to the old one.
        let _ = fs::remove_file(&exe).and_then(|_| fs::rename(with_suffix(&exe, ".old"), &exe));
        format!("La nuova versione non si avvia: {e}")
    })
}

/// Starts Windows Installer, which replaces the installed app.
fn install_msi(msi: &Path) -> Result<(), String> {
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    // /passive shows only the progress; AUTOLAUNCHAPP reopens the app when it is done.
    Command::new(PathBuf::from(system).join(r"System32\msiexec.exe"))
        .arg("/i")
        .arg(msi)
        .args(["/passive", "/norestart", "AUTOLAUNCHAPP=True"])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Impossibile avviare l'installazione: {e}"))
}

/// Reads the latest version from GitHub and compares it with this one.
fn check(app: &AppHandle) -> Result<UpdateStatus, String> {
    let json = download_text(&format!("{RELEASES_URL}/latest/download/version.json"))?;
    compare(&json, &app.package_info().version)
}

/// Runs `job` off the interface thread.
async fn in_background<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(job).await.map_err(|e| e.to_string())?
}

/// Tells the interface whether a new version exists.
#[tauri::command]
pub async fn cmd_check_updates(app: AppHandle) -> Result<UpdateStatus, String> {
    in_background(move || check(&app)).await
}

/// The verified download, ready to be installed.
static READY: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Downloads and verifies the latest version. The app keeps working in the meantime.
#[tauri::command]
pub async fn cmd_download_update(app: AppHandle) -> Result<(), String> {
    in_background(move || {
        // Held for the whole download, so two of them never write the same file.
        let mut ready = READY.try_lock().map_err(|_| "Aggiornamento già in corso")?;
        *ready = None;
        // Asked again, so what gets installed never depends on values from the interface.
        let latest = check(&app)?;
        if !latest.available {
            return Err("Hai già l'ultima versione".into());
        }
        let target = download_target()?;
        if let Err(e) = download_update(&app, &latest.latest, &target) {
            let _ = fs::remove_file(&target);
            return Err(e);
        }
        *ready = Some(target);
        Ok(())
    })
    .await
}

/// Installs the downloaded version and closes the app. The new version opens by itself.
#[tauri::command]
pub async fn cmd_install_update(app: AppHandle) -> Result<(), String> {
    in_background(move || {
        let mut ready = READY.try_lock().map_err(|_| "Aggiornamento già in corso")?;
        let file = ready.take().ok_or("Scarica prima l'aggiornamento")?;
        if PORTABLE {
            install_portable(&file)?;
        } else {
            install_msi(&file)?;
        }
        app.exit(0);
        Ok(())
    })
    .await
}

/// Opens the source code page. The address never comes from outside the app.
#[tauri::command]
pub fn cmd_open_source_page() -> Result<(), String> {
    Command::new("explorer.exe").arg(SOURCE_URL).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLISHED: &str = include_str!("../../version.json");
    const CURRENT: &str = env!("CARGO_PKG_VERSION");

    #[test]
    fn every_version_number_is_the_same() {
        let status = compare(PUBLISHED, &Version::parse(CURRENT).unwrap()).unwrap();
        assert_eq!(status.latest, CURRENT, "update version.json together with Cargo.toml");
        assert_eq!(status.changelog[0].version, CURRENT);
        assert!(!status.available);
        for json in [include_str!("../tauri.conf.json"), include_str!("../../package.json")] {
            let conf: serde_json::Value = serde_json::from_str(json).unwrap();
            assert_eq!(conf["version"], CURRENT);
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        let file = |v: &str| format!(r#"{{"version":"{v}","changelog":[]}}"#);
        let version = |v: &str| Version::parse(v).unwrap();
        assert!(compare(&file("0.10.0"), &version("0.9.0")).unwrap().available);
        assert!(!compare(&file("0.0.9"), &version("0.1.0")).unwrap().available);
        assert!(compare(&file("../nuova"), &version("0.1.0")).is_err());
        assert!(compare("<html>", &version("0.1.0")).is_err());
    }

    #[test]
    fn checksums_are_matched_by_exact_name() {
        let sums = "AA11  Diamond-ShiftDeck-Setup.msi\nbb22 *Diamond-ShiftDeck-Portable.exe\n";
        assert_eq!(expected_hash(sums, "Diamond-ShiftDeck-Setup.msi").unwrap(), "aa11");
        assert_eq!(expected_hash(sums, "Diamond-ShiftDeck-Portable.exe").unwrap(), "bb22");
        assert_eq!(expected_hash(sums, "Setup.msi"), None);
    }

    #[test]
    fn swapping_keeps_the_path_and_recovers_from_errors() {
        let dir = std::env::temp_dir().join(format!("swap è {}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let (exe, new) = (dir.join("app.exe"), dir.join("app.exe.new"));
        fs::write(&exe, "v1").unwrap();

        // The new file is missing: the old one must still be there.
        assert!(swap_executable(&exe, &new).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"v1");

        fs::write(&new, "v2").unwrap();
        swap_executable(&exe, &new).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"v2");
        assert_eq!(fs::read(with_suffix(&exe, ".old")).unwrap(), b"v1");
        fs::remove_dir_all(&dir).unwrap();
    }
}
