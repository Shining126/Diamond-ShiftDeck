//! # `shiftdeck-core`
//!
//! Offline-first core processing engine for **Diamond ShiftDeck**.
//!
//! This crate intentionally contains zero UI or network dependencies so it can be embedded
//! inside both the Tauri v2 desktop binary (`diamond-shiftdeck.exe`) and the standalone
//! lightweight command-line tool (`shiftdeck-cli.exe`).
//!
//! ## Modules
//! - [`fs_safe`]: Atomic sibling-`.tmp` file writes, Windows lock retries, and bundled binary lookup.
//! - [`pdf`]: High-fidelity PDFium rendering, `lopdf` structural edits, and native PDF vector annotations.
//! - [`converter`]: EXIF-normalized image conversion (`fast_image_resize` + `oxipng`) and FFmpeg video pipelines bound to Windows Job Objects.
//! - [`embedded`]: Files carried inside the portable executable, unpacked on first use.
//! - [`queue`]: Bounded-channel parallel worker pool with cooperative cancellation.
//! - [`ipc`]: Windows Named Pipe single-instance aggregation for multi-file Explorer actions.

pub mod converter;
pub mod embedded;
pub mod error;
pub mod fs_safe;
pub mod ipc;
pub mod pdf;
pub mod queue;
