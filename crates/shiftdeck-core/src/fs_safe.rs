use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use uuid::Uuid;

use crate::error::{Result, ShiftDeckError};

const REPLACE_RETRIES: usize = 3;
const REPLACE_RETRY_DELAY: Duration = Duration::from_millis(50);

/// RAII guard for temporary `.tmp` files created next to the target destination.
/// Ensures `.tmp` artifacts are automatically deleted on error, panic, or cancellation.
pub struct TempFileGuard {
    path: PathBuf,
    committed: bool,
}

impl TempFileGuard {
    /// Creates a unique `.tmp` path in the same directory as `target` so the final
    /// rename stays atomic on the same NTFS volume.
    pub fn for_target(target: &Path) -> Result<Self> {
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent).map_err(|source| ShiftDeckError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let mut tmp_name = OsString::new();
        if let Some(file_name) = target.file_name() {
            tmp_name.push(file_name);
        } else {
            tmp_name.push("shiftdeck_output");
        }
        tmp_name.push(format!(".{}.tmp", Uuid::new_v4()));

        let tmp_path = parent.join(tmp_name);
        Ok(Self {
            path: tmp_path,
            committed: false,
        })
    }

    /// Creates a unique `.tmp` file inside `dir` with an optional extension suffix
    /// (useful when FFmpeg needs a known container extension before `.tmp` or vice-versa).
    pub fn in_dir(dir: &Path, stem: &str, suffix: &str) -> Result<Self> {
        if !dir.as_os_str().is_empty() && !dir.exists() {
            fs::create_dir_all(dir).map_err(|source| ShiftDeckError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        let mut name = OsString::from(stem);
        name.push(format!(".{}.{}.tmp", Uuid::new_v4(), suffix));
        Ok(Self {
            path: dir.join(name),
            committed: false,
        })
    }

    /// The temporary file to write to.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Atomically replaces `target` with this temporary file using short retries
    /// to survive transient Windows Defender / Explorer preview locks.
    pub fn commit_to(mut self, target: &Path, overwrite: bool) -> Result<PathBuf> {
        if !overwrite && target.exists() {
            return Err(ShiftDeckError::DestinationExists(target.to_path_buf()));
        }
        atomic_replace(&self.path, target)?;
        self.committed = true;
        Ok(target.to_path_buf())
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if !self.committed && self.path.exists() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Writes `bytes` atomically to `target` through a sibling `.tmp` file.
pub fn write_bytes_atomic(target: &Path, bytes: &[u8], overwrite: bool) -> Result<PathBuf> {
    if !overwrite && target.exists() {
        return Err(ShiftDeckError::DestinationExists(target.to_path_buf()));
    }

    let guard = TempFileGuard::for_target(target)?;
    {
        let mut file = File::create(guard.path()).map_err(|source| ShiftDeckError::Io {
            path: guard.path().to_path_buf(),
            source,
        })?;
        file.write_all(bytes).map_err(|source| ShiftDeckError::Io {
            path: guard.path().to_path_buf(),
            source,
        })?;
        file.sync_all().map_err(|source| ShiftDeckError::Io {
            path: guard.path().to_path_buf(),
            source,
        })?;
    }
    guard.commit_to(target, overwrite)
}

/// Writes via a writer closure atomically to `target` through a sibling `.tmp` file.
pub fn write_with_atomic<F>(target: &Path, overwrite: bool, writer: F) -> Result<PathBuf>
where
    F: FnOnce(&Path) -> Result<()>,
{
    if !overwrite && target.exists() {
        return Err(ShiftDeckError::DestinationExists(target.to_path_buf()));
    }
    let guard = TempFileGuard::for_target(target)?;
    writer(guard.path())?;
    guard.commit_to(target, overwrite)
}

/// Replaces `dest` with `src`, retrying briefly on Windows sharing violations
/// (`ERROR_SHARING_VIOLATION` / `PermissionDenied`).
pub fn atomic_replace(src: &Path, dest: &Path) -> Result<()> {
    let mut last_err: Option<std::io::Error> = None;

    for attempt in 0..REPLACE_RETRIES {
        match replace_once(src, dest) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let is_lock = is_sharing_or_lock_error(&err);
                last_err = Some(err);
                if is_lock && attempt + 1 < REPLACE_RETRIES {
                    thread::sleep(REPLACE_RETRY_DELAY);
                    continue;
                }
                break;
            }
        }
    }

    let err = last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::Other, "atomic replace failed")
    });

    if is_sharing_or_lock_error(&err) {
        Err(ShiftDeckError::FileLocked {
            path: dest.to_path_buf(),
            source: err,
        })
    } else {
        Err(ShiftDeckError::Io {
            path: dest.to_path_buf(),
            source: err,
        })
    }
}

/// Moves `src` over `dest` in one step.
#[cfg(windows)]
fn replace_once(src: &Path, dest: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let src_wide: Vec<u16> = src.as_os_str().encode_wide().chain(Some(0)).collect();
    let dest_wide: Vec<u16> = dest.as_os_str().encode_wide().chain(Some(0)).collect();

    let ok = unsafe {
        MoveFileExW(
            src_wide.as_ptr(),
            dest_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };

    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Moves `src` over `dest` in one step.
#[cfg(not(windows))]
fn replace_once(src: &Path, dest: &Path) -> std::io::Result<()> {
    fs::rename(src, dest)
}

/// True when another program, such as an antivirus, is holding the file.
fn is_sharing_or_lock_error(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    matches!(err.raw_os_error(), Some(32) | Some(33) | Some(5))
}

/// Resolves a non-destructive output path: if `desired` already exists and `overwrite` is false,
/// appends `_1`, `_2`, ... before the extension so existing files are never silently clobbered.
pub fn non_destructive_path(desired: &Path, overwrite: bool) -> PathBuf {
    if overwrite || !desired.exists() {
        return desired.to_path_buf();
    }

    let parent = desired.parent().unwrap_or_else(|| Path::new("."));
    let stem = desired
        .file_stem()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| OsString::from("output"));
    let ext = desired.extension().map(|e| e.to_os_string());

    for idx in 1..10_000u32 {
        let mut candidate_name = stem.clone();
        candidate_name.push(format!("_{idx}"));
        if let Some(ref e) = ext {
            candidate_name.push(".");
            candidate_name.push(e);
        }
        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }

    let mut fallback = stem;
    fallback.push(format!("_{}", Uuid::new_v4()));
    if let Some(e) = ext {
        fallback.push(".");
        fallback.push(e);
    }
    parent.join(fallback)
}

/// Reads an entire file into memory and closes the OS handle immediately.
/// Avoids keeping persistent file locks on Windows while viewing or editing.
pub fn read_all_release_handle(path: &Path) -> Result<Vec<u8>> {
    if !path.exists() {
        return Err(ShiftDeckError::FileNotFound(path.to_path_buf()));
    }
    fs::read(path).map_err(|source| ShiftDeckError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Finds a native binary shipped with the app (`pdfium.dll`, `ffmpeg.exe`), looking in:
/// 1. the path set in `env_var`, if any;
/// 2. the files embedded in the portable executable;
/// 3. the folder of the executable and its `bin/` subfolder (installed app);
/// 4. in development builds only, the `bin/` folder of the repository.
///
/// None of these depends on where the app is, so it can run from any folder.
pub fn locate_bundled_binary(file_name: &str, env_var: Option<&str>) -> Option<PathBuf> {
    if let Some(val) = env_var.and_then(std::env::var_os) {
        let path = PathBuf::from(val);
        for candidate in [path.join(file_name), path] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    match crate::embedded::unpack(file_name) {
        Some(Ok(path)) => return Some(path),
        Some(Err(e)) => eprintln!("Impossibile estrarre {file_name}: {e}"),
        None => {}
    }

    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    let mut candidates = vec![exe_dir.join(file_name), exe_dir.join("bin").join(file_name)];
    // Never done in release builds: a stray `bin/` in a parent folder must not be trusted.
    if cfg!(debug_assertions) {
        candidates.extend(exe_dir.ancestors().take(6).map(|dir| dir.join("bin").join(file_name)));
    }
    candidates.into_iter().find(|path| path.is_file())
}
