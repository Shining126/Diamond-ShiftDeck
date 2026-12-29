//! Safe local FFmpeg video pipeline:
//! - Uses `Command::arg()` with normalized absolute/prefixed `OsStr` paths (immune to shell and dash-flag injection).
//! - Explicit BT.709 -> RGBA sRGB color matrix handling and two-pass palette GIF synthesis.
//! - Binds every child `ffmpeg.exe` process to a Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)
//!   so cancelling or closing the app never leaves orphan background processes or `.tmp` leftovers.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{Result, ShiftDeckError};
use crate::fs_safe::{atomic_replace, locate_bundled_binary, non_destructive_path, TempFileGuard};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoConvertMode {
    Gif,
    PngFrames,
    JpgFrames,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoWarning {
    pub code: String,
    pub message: String,
    pub suggested_fps: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfo {
    pub path: String,
    pub file_size_bytes: u64,
    pub duration_seconds: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub warnings: Vec<VideoWarning>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoConvertOptions {
    pub mode: VideoConvertMode,
    /// Target frames per second (e.g. `10.0` for GIF, `1.0` for 1 frame every second).
    pub fps: f32,
    /// Optional target width (height computed automatically preserving aspect ratio).
    pub max_width: Option<u32>,
    /// Quality 1..=100 for JPG frames.
    pub quality: u8,
    /// Optional start time in seconds.
    pub start_seconds: Option<f64>,
    /// Optional clip duration limit in seconds.
    pub duration_seconds: Option<f64>,
    /// Hard safety cap on extracted image frames to prevent disk/OOM blowups (default 500).
    pub max_frames: Option<u32>,
    pub overwrite: bool,
}

impl Default for VideoConvertOptions {
    fn default() -> Self {
        Self {
            mode: VideoConvertMode::Gif,
            fps: 10.0,
            max_width: Some(720),
            quality: 90,
            start_seconds: None,
            duration_seconds: None,
            max_frames: Some(500),
            overwrite: false,
        }
    }
}

/// Tells whether video conversion can work, without unpacking the embedded FFmpeg.
pub fn ffmpeg_available() -> bool {
    crate::embedded::contains("ffmpeg.exe") || locate_ffmpeg().is_ok()
}

/// Finds FFmpeg among the files shipped with the app, then in the system `PATH`.
pub fn locate_ffmpeg() -> Result<PathBuf> {
    if let Some(p) = locate_bundled_binary("ffmpeg.exe", Some("SHIFTDECK_FFMPEG_PATH")) {
        return Ok(p);
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("ffmpeg.exe");
            if candidate.is_file() {
                return Ok(candidate);
            }
            let unix_candidate = dir.join("ffmpeg");
            if unix_candidate.is_file() {
                return Ok(unix_candidate);
            }
        }
    }
    Err(ShiftDeckError::FfmpegUnavailable(
        "Posiziona ffmpeg.exe in bin/ o nel PATH di sistema".into(),
    ))
}

/// Ensures paths passed to `ffmpeg -i` can never be parsed as CLI flags (e.g. `-evil.mp4`)
/// by resolving to an absolute path or prefixing relative paths with `.\`.
fn safe_ffmpeg_input_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    if let Ok(abs) = std::env::current_dir().map(|cwd| cwd.join(path)) {
        return abs;
    }
    Path::new(".").join(path)
}

/// Probes duration and dimensions of a video file using `ffmpeg -i` (no separate ffprobe needed).
pub fn inspect_video(path: &Path, requested_fps: f32) -> Result<VideoInfo> {
    if !path.exists() {
        return Err(ShiftDeckError::FileNotFound(path.to_path_buf()));
    }
    let file_size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let ffmpeg = locate_ffmpeg()?;
    let safe_input = safe_ffmpeg_input_path(path);

    let mut cmd = Command::new(&ffmpeg);
    cmd.arg("-hide_banner")
        .arg("-i")
        .arg(safe_input.as_os_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    hide_console_window(&mut cmd);

    let output = cmd
        .output()
        .map_err(|e| ShiftDeckError::FfmpegUnavailable(format!("Avvio ffmpeg fallito: {e}")))?;
    let stderr = String::from_utf8_lossy(&output.stderr);

    let duration_seconds = parse_ffmpeg_duration(&stderr).unwrap_or(0.0);
    let (width, height) = parse_ffmpeg_dimensions(&stderr);

    let fps = requested_fps.clamp(0.1, 60.0);
    let estimated_frames = (duration_seconds * fps as f64).ceil() as u64;
    let mut warnings = Vec::new();

    if duration_seconds > 15.0 {
        warnings.push(VideoWarning {
            code: "gif_long_duration".into(),
            message: format!(
                "Il video dura {:.1} s (oltre 15 s). Per una GIF leggera imposta 8-10 fps o ritaglia una porzione.",
                duration_seconds
            ),
            suggested_fps: 10.0,
        });
    }
    if estimated_frames > 200 {
        let suggested = (200.0 / duration_seconds.max(1.0)).clamp(0.2, 10.0) as f32;
        warnings.push(VideoWarning {
            code: "many_frames".into(),
            message: format!(
                "Con {:.1} fps verrebbero estratti circa {} frame (oltre 200). Valuta 1 frame ogni secondo o riduci gli fps.",
                fps, estimated_frames
            ),
            suggested_fps: (suggested * 10.0).round() / 10.0,
        });
    }

    Ok(VideoInfo {
        path: path.to_string_lossy().into_owned(),
        file_size_bytes,
        duration_seconds,
        width,
        height,
        warnings,
    })
}

/// Converts a video into a high-quality two-pass palette GIF or PNG/JPG image sequence.
/// Every spawned `ffmpeg.exe` is bound to a Windows Job Object with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so closing the app or cancelling kills it cleanly.
pub fn convert_video(
    input: &Path,
    output: &Path,
    options: &VideoConvertOptions,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Vec<PathBuf>> {
    if !input.exists() {
        return Err(ShiftDeckError::FileNotFound(input.to_path_buf()));
    }
    let ffmpeg = locate_ffmpeg()?;
    let safe_input = safe_ffmpeg_input_path(input);
    let fps = options.fps.clamp(0.1, 60.0);

    match options.mode {
        VideoConvertMode::Gif => {
            let final_target = non_destructive_path(output, options.overwrite);
            let parent = final_target.parent().unwrap_or_else(|| Path::new("."));
            if !parent.as_os_str().is_empty() && !parent.exists() {
                fs::create_dir_all(parent).map_err(|source| ShiftDeckError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }

            // Use a sibling `.tmp` file guarded by RAII Drop cleanup.
            let guard = TempFileGuard::for_target(&final_target)?;
            let scale_filter = build_color_safe_scale(options.max_width);
            let filter_complex = format!(
                "fps={fps:.3},{scale_filter},split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=3"
            );

            let mut cmd = Command::new(&ffmpeg);
            cmd.arg("-hide_banner")
                .arg("-loglevel")
                .arg("error")
                .arg("-y");
            apply_trim_args(&mut cmd, options);
            cmd.arg("-i")
                .arg(safe_input.as_os_str())
                .arg("-vf")
                .arg(&filter_complex)
                .arg("-f")
                .arg("gif")
                .arg(guard.path().as_os_str())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            hide_console_window(&mut cmd);

            run_with_job_object_and_cancel(cmd, cancel)?;
            let committed = guard.commit_to(&final_target, options.overwrite)?;
            Ok(vec![committed])
        }
        VideoConvertMode::PngFrames | VideoConvertMode::JpgFrames => {
            let out_dir = output;
            if !out_dir.exists() {
                fs::create_dir_all(out_dir).map_err(|source| ShiftDeckError::Io {
                    path: out_dir.to_path_buf(),
                    source,
                })?;
            }

            // Stage extracted frames in a temporary sibling folder so cancellation leaves zero leftovers.
            let stage_dir = out_dir.join(format!(".shiftdeck_frames_{}.tmp", Uuid::new_v4()));
            fs::create_dir_all(&stage_dir).map_err(|source| ShiftDeckError::Io {
                path: stage_dir.clone(),
                source,
            })?;
            let _stage_guard = TempDirGuard {
                path: stage_dir.clone(),
            };

            let ext = if options.mode == VideoConvertMode::PngFrames {
                "png"
            } else {
                "jpg"
            };
            let stem = input
                .file_stem()
                .map(|s| s.to_os_string())
                .unwrap_or_else(|| OsString::from("frame"));

            let mut pattern = stem.clone();
            pattern.push(format!("_frame_%04d.{ext}"));
            let staged_pattern = stage_dir.join(pattern);

            let scale_filter = build_color_safe_scale(options.max_width);
            let vf = format!("fps={fps:.3},{scale_filter}");

            let mut cmd = Command::new(&ffmpeg);
            cmd.arg("-hide_banner")
                .arg("-loglevel")
                .arg("error")
                .arg("-y");
            apply_trim_args(&mut cmd, options);
            cmd.arg("-i")
                .arg(safe_input.as_os_str())
                .arg("-vf")
                .arg(&vf);
            if let Some(max_f) = options.max_frames {
                if max_f > 0 {
                    cmd.arg("-frames:v").arg(max_f.to_string());
                }
            }
            if options.mode == VideoConvertMode::JpgFrames {
                // Map quality 1..=100 -> ffmpeg qscale:v 31..=2.
                let q = options.quality.clamp(1, 100);
                let qv = (31 - ((q as i32 * 29) / 100)).clamp(2, 31);
                cmd.arg("-q:v").arg(qv.to_string());
            }
            cmd.arg(staged_pattern.as_os_str())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            hide_console_window(&mut cmd);

            run_with_job_object_and_cancel(cmd, cancel)?;

            let mut staged_files: Vec<PathBuf> = fs::read_dir(&stage_dir)
                .map_err(|source| ShiftDeckError::Io {
                    path: stage_dir.clone(),
                    source,
                })?
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|p| p.is_file())
                .collect();
            staged_files.sort();

            if staged_files.is_empty() {
                return Err(ShiftDeckError::Video(
                    "FFmpeg non ha prodotto alcun frame dal video".into(),
                ));
            }

            let mut outputs = Vec::with_capacity(staged_files.len());
            for staged in staged_files {
                let Some(file_name) = staged.file_name() else {
                    continue;
                };
                let desired = out_dir.join(file_name);
                let final_target = non_destructive_path(&desired, options.overwrite);
                atomic_replace(&staged, &final_target)?;
                outputs.push(final_target);
            }
            Ok(outputs)
        }
    }
}

struct TempDirGuard {
    path: PathBuf,
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.path.exists() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// FFmpeg filter that resizes the video and keeps its colors correct.
fn build_color_safe_scale(max_width: Option<u32>) -> String {
    match max_width.filter(|&w| w >= 32) {
        Some(w) => format!(
            "scale='min({w},iw)':-2:flags=lanczos:in_color_matrix=auto:out_color_matrix=bt709:out_range=full,format=rgba"
        ),
        None => {
            "scale=iw:ih:flags=lanczos:in_color_matrix=auto:out_color_matrix=bt709:out_range=full,format=rgba"
                .to_string()
        }
    }
}

/// Adds the start and the duration to convert, if given.
fn apply_trim_args(cmd: &mut Command, options: &VideoConvertOptions) {
    if let Some(start) = options.start_seconds {
        if start > 0.0 {
            cmd.arg("-ss").arg(format!("{start:.3}"));
        }
    }
    if let Some(dur) = options.duration_seconds {
        if dur > 0.0 {
            cmd.arg("-t").arg(format!("{dur:.3}"));
        }
    }
}

/// Prevents a black console window from appearing.
#[cfg(windows)]
fn hide_console_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// Prevents a black console window from appearing.
#[cfg(not(windows))]
fn hide_console_window(_cmd: &mut Command) {}

/// Runs `cmd` while attaching the child process to a Windows Job Object configured with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Polls cancellation every 40ms.
fn run_with_job_object_and_cancel(
    mut cmd: Command,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<()> {
    let mut child = cmd
        .spawn()
        .map_err(|e| ShiftDeckError::FfmpegUnavailable(format!("Avvio ffmpeg fallito: {e}")))?;

    let _job = WindowsJobGuard::attach(&child);

    loop {
        if cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ShiftDeckError::Cancelled);
        }

        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                let mut err_buf = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut err_buf);
                }
                return Err(ShiftDeckError::Video(format!(
                    "FFmpeg terminato con errore ({}): {}",
                    status,
                    err_buf.trim()
                )));
            }
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(e) => {
                let _ = child.kill();
                return Err(ShiftDeckError::Video(format!(
                    "Errore attesa processo FFmpeg: {e}"
                )));
            }
        }
    }
}

#[cfg(windows)]
struct WindowsJobGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl WindowsJobGuard {
    /// Ties FFmpeg to this process, so it is closed together with the app.
    fn attach(child: &Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(job);
                return None;
            }
            let proc_handle = child.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
            if AssignProcessToJobObject(job, proc_handle) == 0 {
                // Can fail if parent is already in a non-nested job on legacy Windows; harmless fallback.
                CloseHandle(job);
                return None;
            }
            Some(Self { handle: job })
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsJobGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(not(windows))]
struct WindowsJobGuard;

#[cfg(not(windows))]
impl WindowsJobGuard {
    /// Ties FFmpeg to this process, so it is closed together with the app.
    fn attach(_child: &Child) -> Option<Self> {
        Some(Self)
    }
}

/// Reads the duration in seconds from the output of FFmpeg.
fn parse_ffmpeg_duration(stderr: &str) -> Option<f64> {
    let idx = stderr.find("Duration:")?;
    let rest = &stderr[idx + "Duration:".len()..];
    let token = rest.split(',').next()?.trim();
    let mut parts = token.split(':');
    let h: f64 = parts.next()?.trim().parse().ok()?;
    let m: f64 = parts.next()?.trim().parse().ok()?;
    let s: f64 = parts.next()?.trim().parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

/// Reads width and height from the output of FFmpeg.
fn parse_ffmpeg_dimensions(stderr: &str) -> (Option<u32>, Option<u32>) {
    for line in stderr.lines() {
        if !line.contains("Video:") {
            continue;
        }
        for part in line.split(',') {
            let trimmed = part.trim();
            let token = trimmed.split_whitespace().next().unwrap_or("");
            if let Some((w_str, h_str)) = token.split_once('x') {
                if let (Ok(w), Ok(h)) = (w_str.parse::<u32>(), h_str.parse::<u32>()) {
                    if w >= 16 && h >= 16 && w <= 16_384 && h <= 16_384 {
                        return (Some(w), Some(h));
                    }
                }
            }
        }
    }
    (None, None)
}
