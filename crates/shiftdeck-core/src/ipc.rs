//! Windows Single-Instance Named Pipe IPC (`\\.\pipe\diamond_shiftdeck_ipc`).
//!
//! Aggregates multi-file Windows Explorer invocations into the single running
//! primary instance in `< 20ms`, enforcing strict payload and path-count limits
//! to prevent local DoS / OOM attacks.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{Result, ShiftDeckError};

/// Named pipe endpoint shared between secondary Explorer launches and the primary app.
pub const NAMED_PIPE_PATH: &str = r"\\.\pipe\diamond_shiftdeck_ipc";
/// Maximum IPC message size accepted on the pipe (1 MiB) to prevent memory exhaustion.
const MAX_IPC_PAYLOAD_BYTES: usize = 1024 * 1024;
/// Maximum number of file paths accepted in a single IPC handoff.
const MAX_IPC_PATHS: usize = 2000;

/// Serializable handoff message sent over the local Named Pipe.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SingleInstancePayload {
    pub mode: String, // "viewer" | "quick-convert" | "split-pdf"
    pub paths: Vec<PathBuf>,
}

/// Attempts to forward file arguments to an already running Diamond ShiftDeck instance
/// via the Windows Named Pipe `\\.\pipe\diamond_shiftdeck_ipc`.
/// Returns `Ok(true)` if forwarded in <20ms, or `Ok(false)` if no primary instance is running.
#[cfg(windows)]
pub fn try_forward_to_primary(payload: &SingleInstancePayload) -> Result<bool> {
    use std::fs::OpenOptions;
    use std::io::Write;

    let serialized = serde_json::to_vec(payload)
        .map_err(|e| ShiftDeckError::Ipc(format!("Serializzazione payload IPC fallita: {e}")))?;

    match OpenOptions::new().write(true).open(NAMED_PIPE_PATH) {
        Ok(mut pipe) => {
            pipe.write_all(&serialized)
                .map_err(|e| ShiftDeckError::Ipc(format!("Invio su Named Pipe fallito: {e}")))?;
            let _ = pipe.flush();
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

#[cfg(not(windows))]
pub fn try_forward_to_primary(_payload: &SingleInstancePayload) -> Result<bool> {
    Ok(false)
}

/// Starts a background listener thread on `\\.\pipe\diamond_shiftdeck_ipc` that aggregates
/// multi-selection Explorer invocations into the single primary app instance.
#[cfg(windows)]
pub fn start_primary_pipe_listener<F>(on_payload: F)
where
    F: Fn(SingleInstancePayload) + Send + 'static,
{
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::thread;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, PIPE_ACCESS_INBOUND};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    let wide_name: Vec<u16> = OsStr::new(NAMED_PIPE_PATH)
        .encode_wide()
        .chain(Some(0))
        .collect();

    thread::spawn(move || loop {
        unsafe {
            let pipe = CreateNamedPipeW(
                wide_name.as_ptr(),
                PIPE_ACCESS_INBOUND,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                64,
                0,
                65_536,
                0,
                std::ptr::null(),
            );
            if pipe == INVALID_HANDLE_VALUE {
                thread::sleep(std::time::Duration::from_millis(250));
                continue;
            }

            let connected = ConnectNamedPipe(pipe, std::ptr::null_mut());
            if connected != 0
                || std::io::Error::last_os_error().raw_os_error() == Some(535)
            // ERROR_PIPE_CONNECTED
            {
                let mut acc = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut oversized = false;
                loop {
                    let mut read_bytes = 0u32;
                    let ok = ReadFile(
                        pipe,
                        chunk.as_mut_ptr(),
                        chunk.len() as u32,
                        &mut read_bytes,
                        std::ptr::null_mut(),
                    );
                    if ok == 0 || read_bytes == 0 {
                        break;
                    }
                    if acc.len().saturating_add(read_bytes as usize) > MAX_IPC_PAYLOAD_BYTES {
                        oversized = true;
                        break;
                    }
                    acc.extend_from_slice(&chunk[..read_bytes as usize]);
                }
                if !oversized {
                    if let Ok(mut payload) = serde_json::from_slice::<SingleInstancePayload>(&acc) {
                        // Cap path count and discard any non-existent entries from untrusted senders.
                        payload.paths.truncate(MAX_IPC_PATHS);
                        payload.paths.retain(|p| p.exists());
                        if !payload.paths.is_empty() {
                            on_payload(payload);
                        }
                    }
                }
            }
            DisconnectNamedPipe(pipe);
            CloseHandle(pipe);
        }
    });
}

#[cfg(not(windows))]
pub fn start_primary_pipe_listener<F>(_on_payload: F)
where
    F: Fn(SingleInstancePayload) + Send + 'static,
{
}
