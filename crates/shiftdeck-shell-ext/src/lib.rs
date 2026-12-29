//! Native Windows 11 File Explorer Context Menu COM Extension (`IExplorerCommand`).
//!
//! Packaged via an MSIX Sparse Package (`windows-shell/AppxManifest.xml`) so
//! **Diamond ShiftDeck** appears natively in the primary Windows 11 right-click menu.
//!
//! ## Safety & Architecture Notes
//! - Uses `checked_mul` for all `CoTaskMemAlloc` UTF-16 buffer allocations.
//! - Passes every selected file path via `Command::arg` (`OsStr`, no shell interpolation).
//! - Shares the active `IShellItemArray` selection via `Arc<Mutex<Vec<PathBuf>>>` between
//!   the root menu and child commands because Windows 11 may pass `NULL` to child `GetState`.

#![cfg(windows)]

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_INVALIDARG, E_NOTIMPL, HMODULE, MAX_PATH,
    S_FALSE, S_OK,
};
use windows::Win32::System::Com::{
    CoTaskMemAlloc, IBindCtx, IClassFactory, IClassFactory_Impl,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::UI::Shell::{
    ECF_DEFAULT, ECF_HASSUBCOMMANDS, ECF_ISSEPARATOR, ECS_ENABLED, ECS_HIDDEN,
    IEnumExplorerCommand, IEnumExplorerCommand_Impl, IExplorerCommand, IExplorerCommand_Impl,
    IShellItemArray, SIGDN_FILESYSPATH,
};
use windows_core::{implement, BOOL, ComObject, GUID, HRESULT, Interface, PWSTR, Ref};

/// CLSID for Diamond ShiftDeck top-level Windows 11 Explorer Command menu:
/// `{8E51B7F1-4D83-4B7E-9A14-31E9A4E20100}`
pub const CLSID_SHIFTDECK_MENU: GUID = GUID::from_u128(0x8E51B7F1_4D83_4B7E_9A14_31E9A4E20100);

static MODULE_HANDLE: AtomicIsize = AtomicIsize::new(0);
static OBJECT_COUNT: AtomicUsize = AtomicUsize::new(0);

#[no_mangle]
pub extern "system" fn DllMain(hinst: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        MODULE_HANDLE.store(hinst.0 as isize, Ordering::Relaxed);
    }
    BOOL(1)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECT_COUNT.load(Ordering::Relaxed) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if rclsid.is_null() || riid.is_null() || ppv.is_null() {
        return E_INVALIDARG;
    }
    *ppv = std::ptr::null_mut();

    if *rclsid != CLSID_SHIFTDECK_MENU {
        return CLASS_E_CLASSNOTAVAILABLE;
    }

    let factory: IClassFactory = ShiftDeckClassFactory.into();
    factory.query(riid, ppv)
}

/// Allocates a null-terminated UTF-16 `PWSTR` on the COM task allocator (`CoTaskMemAlloc`)
/// using checked multiplication to guarantee overflow safety.
fn alloc_co_task_pwstr(text: &str) -> windows_core::Result<PWSTR> {
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let byte_len = wide
        .len()
        .checked_mul(std::mem::size_of::<u16>())
        .ok_or_else(|| windows_core::Error::from_hresult(windows::Win32::Foundation::E_OUTOFMEMORY))?;
    unsafe {
        let mem = CoTaskMemAlloc(byte_len) as *mut u16;
        if mem.is_null() {
            return Err(windows_core::Error::from_hresult(
                windows::Win32::Foundation::E_OUTOFMEMORY,
            ));
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), mem, wide.len());
        Ok(PWSTR(mem))
    }
}

/// Finds the app, which is in the same folder as this DLL.
fn resolve_shiftdeck_exe() -> Option<PathBuf> {
    let raw = MODULE_HANDLE.load(Ordering::Relaxed);
    if raw == 0 {
        return None;
    }
    let hmod = HMODULE(raw as *mut c_void);
    let mut buf = vec![0u16; MAX_PATH as usize * 4];
    let len = unsafe { GetModuleFileNameW(Some(hmod), &mut buf) } as usize;
    if len == 0 {
        return None;
    }
    let dll_path = PathBuf::from(OsString::from_wide(&buf[..len]));
    let dir = dll_path.parent()?;
    for candidate in [
        dir.join("diamond-shiftdeck.exe"),
        dir.join("..\\target\\release\\diamond-shiftdeck.exe"),
        dir.join("..\\..\\target\\release\\diamond-shiftdeck.exe"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Reads the selected files from Explorer.
fn extract_paths(psi_item_array: Ref<'_, IShellItemArray>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Some(array) = psi_item_array.as_ref() else {
        return paths;
    };
    let count = unsafe { array.GetCount().unwrap_or(0) };
    for idx in 0..count {
        if let Ok(item) = unsafe { array.GetItemAt(idx) } {
            if let Ok(pwstr) = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) } {
                if !pwstr.is_null() {
                    let s = unsafe { pwstr.to_string().unwrap_or_default() };
                    unsafe {
                        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const c_void));
                    }
                    if !s.is_empty() {
                        paths.push(PathBuf::from(s));
                    }
                }
            }
        }
    }
    paths
}

fn resolve_or_cache_paths(
    psi_item_array: Ref<'_, IShellItemArray>,
    shared: &Arc<Mutex<Vec<PathBuf>>>,
) -> Vec<PathBuf> {
    let fresh = extract_paths(psi_item_array);
    if !fresh.is_empty() {
        if let Ok(mut guard) = shared.lock() {
            *guard = fresh.clone();
        }
        return fresh;
    }
    shared
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionKind {
    Pdf,
    Image,
    Video,
    Mixed,
    Empty,
}

/// Extension of a file, in lower case.
fn ext_lower(p: &PathBuf) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Decides which entries make sense for the selected files.
fn classify_selection(paths: &[PathBuf]) -> SelectionKind {
    if paths.is_empty() {
        return SelectionKind::Empty;
    }
    let mut has_pdf = false;
    let mut has_img = false;
    let mut has_vid = false;
    for p in paths {
        match ext_lower(p).as_str() {
            "pdf" => has_pdf = true,
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" | "ico" => has_img = true,
            "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" => has_vid = true,
            _ => {}
        }
    }
    match (has_pdf, has_img, has_vid) {
        (true, false, false) => SelectionKind::Pdf,
        (false, true, false) => SelectionKind::Image,
        (false, false, true) => SelectionKind::Video,
        _ => SelectionKind::Mixed,
    }
}

/// Starts the app with the selected files.
fn spawn_shiftdeck(extra_args: &[&str], paths: &[PathBuf]) {
    let Some(exe) = resolve_shiftdeck_exe() else {
        return;
    };
    let mut cmd = Command::new(exe);
    for a in extra_args {
        cmd.arg(a);
    }
    for p in paths {
        cmd.arg(p.as_os_str());
    }
    let _ = cmd.spawn();
}

#[implement(IClassFactory)]
struct ShiftDeckClassFactory;

impl IClassFactory_Impl for ShiftDeckClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<'_, windows_core::IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows_core::Result<()> {
        if !punkouter.is_null() {
            return Err(windows_core::Error::from_hresult(CLASS_E_NOAGGREGATION));
        }
        if riid.is_null() || ppvobject.is_null() {
            return Err(windows_core::Error::from_hresult(E_INVALIDARG));
        }
        let cmd: IExplorerCommand = RootMenuCommand::new().into();
        let hr = unsafe { cmd.query(riid, ppvobject) };
        hr.ok()
    }

    fn LockServer(&self, flock: BOOL) -> windows_core::Result<()> {
        if flock.as_bool() {
            OBJECT_COUNT.fetch_add(1, Ordering::Relaxed);
        } else {
            OBJECT_COUNT.fetch_sub(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

/// Top-level "Diamond ShiftDeck" menu in Windows 11 primary context menu.
/// Uses a clean single-level submenu (Windows 11 XAML flyout reliably displays 1 submenu level):
///   1. Apri e annota PDF / Apri in Diamond ShiftDeck
///   ---
///   2. Direct headless conversion targets dynamically filtered by the selected file's format
///      (no GUI launched; converts locally and shows a Windows notification!)
///   ---
///   3. Altre opzioni… (opens Quick Convert only if needed)
#[implement(IExplorerCommand)]
struct RootMenuCommand {
    shared_paths: Arc<Mutex<Vec<PathBuf>>>,
}

impl RootMenuCommand {
    fn new() -> Self {
        OBJECT_COUNT.fetch_add(1, Ordering::Relaxed);
        Self {
            shared_paths: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl Drop for RootMenuCommand {
    fn drop(&mut self) {
        OBJECT_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
}

impl IExplorerCommand_Impl for RootMenuCommand_Impl {
    fn GetTitle(&self, psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        let _ = resolve_or_cache_paths(psiitemarray, &self.shared_paths);
        alloc_co_task_pwstr("Diamond ShiftDeck")
    }

    fn GetIcon(&self, _psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        if let Some(exe) = resolve_shiftdeck_exe() {
            alloc_co_task_pwstr(&format!("{},0", exe.to_string_lossy()))
        } else {
            Err(windows_core::Error::from_hresult(E_NOTIMPL))
        }
    }

    fn GetToolTip(&self, _psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        alloc_co_task_pwstr("Apri o converti file offline con Diamond ShiftDeck")
    }

    fn GetCanonicalName(&self) -> windows_core::Result<GUID> {
        Ok(CLSID_SHIFTDECK_MENU)
    }

    fn GetState(
        &self,
        psiitemarray: Ref<'_, IShellItemArray>,
        _foktobeslow: BOOL,
    ) -> windows_core::Result<u32> {
        let _ = resolve_or_cache_paths(psiitemarray, &self.shared_paths);
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(
        &self,
        psiitemarray: Ref<'_, IShellItemArray>,
        _pbc: Ref<'_, IBindCtx>,
    ) -> windows_core::Result<()> {
        let paths = resolve_or_cache_paths(psiitemarray, &self.shared_paths);
        if !paths.is_empty() {
            spawn_shiftdeck(&[], &paths);
        }
        Ok(())
    }

    fn GetFlags(&self) -> windows_core::Result<u32> {
        Ok(ECF_HASSUBCOMMANDS.0 as u32)
    }

    fn EnumSubCommands(&self) -> windows_core::Result<IEnumExplorerCommand> {
        let s = Arc::clone(&self.shared_paths);
        let cmds: Vec<IExplorerCommand> = vec![
            SubActionCommand::new(SubAction::Open, Arc::clone(&s)).into(),
            SeparatorCommand::new(0x20).into(),
            SubActionCommand::new(SubAction::ConvertPdf, Arc::clone(&s)).into(),
            SubActionCommand::new(SubAction::ConvertPng, Arc::clone(&s)).into(),
            SubActionCommand::new(SubAction::ConvertJpg, Arc::clone(&s)).into(),
            SubActionCommand::new(SubAction::ConvertWebp, Arc::clone(&s)).into(),
            SubActionCommand::new(SubAction::ConvertGif, Arc::clone(&s)).into(),
            SubActionCommand::new(SubAction::ConvertPngFrames, Arc::clone(&s)).into(),
            SubActionCommand::new(SubAction::ConvertJpgFrames, Arc::clone(&s)).into(),
            SeparatorCommand::new(0x21).into(),
            SubActionCommand::new(SubAction::OpenQuickConvertGui, s).into(),
        ];
        Ok(CommandEnum::new(cmds).into())
    }
}

#[implement(IExplorerCommand)]
struct SeparatorCommand {
    id_offset: u128,
}

impl SeparatorCommand {
    fn new(id_offset: u128) -> Self {
        OBJECT_COUNT.fetch_add(1, Ordering::Relaxed);
        Self { id_offset }
    }
}

impl Drop for SeparatorCommand {
    fn drop(&mut self) {
        OBJECT_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
}

impl IExplorerCommand_Impl for SeparatorCommand_Impl {
    fn GetTitle(&self, _psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        Err(windows_core::Error::from_hresult(E_NOTIMPL))
    }

    fn GetIcon(&self, _psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        Err(windows_core::Error::from_hresult(E_NOTIMPL))
    }

    fn GetToolTip(&self, _psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        Err(windows_core::Error::from_hresult(E_NOTIMPL))
    }

    fn GetCanonicalName(&self) -> windows_core::Result<GUID> {
        Ok(GUID::from_u128(
            0x8E51B7F1_4D83_4B7E_9A14_31E9A4E20100 + self.id_offset,
        ))
    }

    fn GetState(
        &self,
        _psiitemarray: Ref<'_, IShellItemArray>,
        _foktobeslow: BOOL,
    ) -> windows_core::Result<u32> {
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(
        &self,
        _psiitemarray: Ref<'_, IShellItemArray>,
        _pbc: Ref<'_, IBindCtx>,
    ) -> windows_core::Result<()> {
        Ok(())
    }

    fn GetFlags(&self) -> windows_core::Result<u32> {
        Ok(ECF_ISSEPARATOR.0 as u32)
    }

    fn EnumSubCommands(&self) -> windows_core::Result<IEnumExplorerCommand> {
        Err(windows_core::Error::from_hresult(E_NOTIMPL))
    }
}

#[derive(Clone, Copy)]
enum SubAction {
    Open,
    ConvertPdf,
    ConvertPng,
    ConvertJpg,
    ConvertWebp,
    ConvertGif,
    ConvertPngFrames,
    ConvertJpgFrames,
    OpenQuickConvertGui,
}

#[implement(IExplorerCommand)]
struct SubActionCommand {
    action: SubAction,
    shared_paths: Arc<Mutex<Vec<PathBuf>>>,
}

impl SubActionCommand {
    fn new(action: SubAction, shared_paths: Arc<Mutex<Vec<PathBuf>>>) -> Self {
        OBJECT_COUNT.fetch_add(1, Ordering::Relaxed);
        Self {
            action,
            shared_paths,
        }
    }
}

impl Drop for SubActionCommand {
    fn drop(&mut self) {
        OBJECT_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
}

impl IExplorerCommand_Impl for SubActionCommand_Impl {
    fn GetTitle(&self, psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        let paths = resolve_or_cache_paths(psiitemarray, &self.shared_paths);
        let kind = classify_selection(&paths);
        let title = match self.action {
            SubAction::Open => {
                if kind == SelectionKind::Pdf {
                    "Apri e annota PDF"
                } else {
                    "Apri in Diamond ShiftDeck"
                }
            }
            SubAction::ConvertPdf => {
                if kind == SelectionKind::Pdf {
                    "Unisci in PDF unico"
                } else {
                    "Converti in PDF"
                }
            }
            SubAction::ConvertPng => "Converti in PNG",
            SubAction::ConvertJpg => "Converti in JPG",
            SubAction::ConvertWebp => "Converti in WEBP",
            SubAction::ConvertGif => "Converti in GIF animata",
            SubAction::ConvertPngFrames => "Estrai frame PNG (1 fps)",
            SubAction::ConvertJpgFrames => "Estrai frame JPG (1 fps)",
            SubAction::OpenQuickConvertGui => "Altre opzioni di conversione…",
        };
        alloc_co_task_pwstr(title)
    }

    fn GetIcon(&self, _psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        if matches!(self.action, SubAction::Open) {
            if let Some(exe) = resolve_shiftdeck_exe() {
                return alloc_co_task_pwstr(&format!("{},0", exe.to_string_lossy()));
            }
        }
        Err(windows_core::Error::from_hresult(E_NOTIMPL))
    }

    fn GetToolTip(&self, _psiitemarray: Ref<'_, IShellItemArray>) -> windows_core::Result<PWSTR> {
        let tip = match self.action {
            SubAction::Open => "Apre il documento nel viewer Diamond ShiftDeck",
            SubAction::OpenQuickConvertGui => "Apre la finestra opzioni (pagine, DPI, qualità, FPS)",
            _ => "Converte subito in locale senza aprire l'interfaccia",
        };
        alloc_co_task_pwstr(tip)
    }

    fn GetCanonicalName(&self) -> windows_core::Result<GUID> {
        let offset = match self.action {
            SubAction::Open => 0x01u128,
            SubAction::ConvertPdf => 0x10,
            SubAction::ConvertPng => 0x11,
            SubAction::ConvertJpg => 0x12,
            SubAction::ConvertWebp => 0x13,
            SubAction::ConvertGif => 0x14,
            SubAction::ConvertPngFrames => 0x15,
            SubAction::ConvertJpgFrames => 0x16,
            SubAction::OpenQuickConvertGui => 0x17,
        };
        Ok(GUID::from_u128(
            0x8E51B7F1_4D83_4B7E_9A14_31E9A4E20100 + offset,
        ))
    }

    fn GetState(
        &self,
        psiitemarray: Ref<'_, IShellItemArray>,
        _foktobeslow: BOOL,
    ) -> windows_core::Result<u32> {
        let paths = resolve_or_cache_paths(psiitemarray, &self.shared_paths);
        let kind = classify_selection(&paths);
        let single_ext = if paths.len() == 1 {
            ext_lower(&paths[0])
        } else {
            String::new()
        };

        let visible = match self.action {
            SubAction::Open | SubAction::OpenQuickConvertGui => true,
            SubAction::ConvertPdf => {
                matches!(kind, SelectionKind::Image | SelectionKind::Empty)
                    || (kind == SelectionKind::Pdf && paths.len() > 1)
            }
            SubAction::ConvertPng => {
                matches!(
                    kind,
                    SelectionKind::Pdf | SelectionKind::Image | SelectionKind::Empty
                ) && single_ext != "png"
            }
            SubAction::ConvertJpg => {
                matches!(
                    kind,
                    SelectionKind::Pdf | SelectionKind::Image | SelectionKind::Empty
                ) && single_ext != "jpg"
                    && single_ext != "jpeg"
            }
            SubAction::ConvertWebp => {
                matches!(
                    kind,
                    SelectionKind::Pdf | SelectionKind::Image | SelectionKind::Empty
                ) && single_ext != "webp"
            }
            SubAction::ConvertGif
            | SubAction::ConvertPngFrames
            | SubAction::ConvertJpgFrames => kind == SelectionKind::Video,
        };

        Ok(if visible {
            ECS_ENABLED.0 as u32
        } else {
            ECS_HIDDEN.0 as u32
        })
    }

    fn Invoke(
        &self,
        psiitemarray: Ref<'_, IShellItemArray>,
        _pbc: Ref<'_, IBindCtx>,
    ) -> windows_core::Result<()> {
        let paths = resolve_or_cache_paths(psiitemarray, &self.shared_paths);
        if paths.is_empty() {
            return Ok(());
        }
        match self.action {
            SubAction::Open => spawn_shiftdeck(&[], &paths),
            SubAction::ConvertPdf => spawn_shiftdeck(&["--headless", "--to", "single_pdf"], &paths),
            SubAction::ConvertPng => spawn_shiftdeck(&["--headless", "--to", "png"], &paths),
            SubAction::ConvertJpg => spawn_shiftdeck(&["--headless", "--to", "jpg"], &paths),
            SubAction::ConvertWebp => spawn_shiftdeck(&["--headless", "--to", "webp"], &paths),
            SubAction::ConvertGif => spawn_shiftdeck(&["--headless", "--to", "gif"], &paths),
            SubAction::ConvertPngFrames => {
                spawn_shiftdeck(&["--headless", "--to", "png_frames"], &paths)
            }
            SubAction::ConvertJpgFrames => {
                spawn_shiftdeck(&["--headless", "--to", "jpg_frames"], &paths)
            }
            SubAction::OpenQuickConvertGui => spawn_shiftdeck(&["--quick-convert"], &paths),
        }
        Ok(())
    }

    fn GetFlags(&self) -> windows_core::Result<u32> {
        Ok(ECF_DEFAULT.0 as u32)
    }

    fn EnumSubCommands(&self) -> windows_core::Result<IEnumExplorerCommand> {
        Err(windows_core::Error::from_hresult(E_NOTIMPL))
    }
}

#[implement(IEnumExplorerCommand)]
struct CommandEnum {
    commands: Vec<IExplorerCommand>,
    cursor: AtomicUsize,
}

impl CommandEnum {
    fn new(commands: Vec<IExplorerCommand>) -> Self {
        OBJECT_COUNT.fetch_add(1, Ordering::Relaxed);
        Self {
            commands,
            cursor: AtomicUsize::new(0),
        }
    }
}

impl Drop for CommandEnum {
    fn drop(&mut self) {
        OBJECT_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
}

impl IEnumExplorerCommand_Impl for CommandEnum_Impl {
    fn Next(
        &self,
        celt: u32,
        pui_command: *mut Option<IExplorerCommand>,
        pcelt_fetched: *mut u32,
    ) -> HRESULT {
        if pui_command.is_null() {
            return E_INVALIDARG;
        }
        let mut fetched = 0u32;
        while fetched < celt {
            let idx = self.cursor.load(Ordering::Relaxed);
            if idx >= self.commands.len() {
                break;
            }
            self.cursor.store(idx + 1, Ordering::Relaxed);
            unsafe {
                pui_command
                    .add(fetched as usize)
                    .write(Some(self.commands[idx].clone()));
            }
            fetched += 1;
        }
        if !pcelt_fetched.is_null() {
            unsafe { *pcelt_fetched = fetched };
        }
        if fetched == celt {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, celt: u32) -> windows_core::Result<()> {
        let next = self
            .cursor
            .load(Ordering::Relaxed)
            .saturating_add(celt as usize);
        self.cursor
            .store(next.min(self.commands.len()), Ordering::Relaxed);
        if next <= self.commands.len() {
            Ok(())
        } else {
            Err(windows_core::Error::from_hresult(S_FALSE))
        }
    }

    fn Reset(&self) -> windows_core::Result<()> {
        self.cursor.store(0, Ordering::Relaxed);
        Ok(())
    }

    fn Clone(&self) -> windows_core::Result<IEnumExplorerCommand> {
        let cloned = ComObject::new(CommandEnum {
            commands: self.commands.clone(),
            cursor: AtomicUsize::new(self.cursor.load(Ordering::Relaxed)),
        });
        OBJECT_COUNT.fetch_add(1, Ordering::Relaxed);
        Ok(cloned.into_interface())
    }
}

#[allow(dead_code)]
fn _keep_os_str_ext_used(s: &std::ffi::OsStr) -> usize {
    s.encode_wide().count()
}
