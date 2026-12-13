//! Win32 FFI for the installer: known folders, Shell Link shortcuts, HKCU registry, process
//! enumeration (read-only: the installer never terminates processes), disk space, the native
//! folder picker and window styling. Every `unsafe` block of the crate lives here.

use std::{
    ffi::{OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, WAIT_OBJECT_0},
        Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
            DwmSetWindowAttribute,
        },
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
                CoUninitialize, IPersistFile, STGM_READ,
            },
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
            },
            SystemInformation::GetLocalTime,
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                QueryFullProcessImageNameW, WaitForSingleObject,
            },
        },
        UI::{
            Shell::{
                FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_UserProgramFiles, FOS_FORCEFILESYSTEM,
                FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, IShellLinkW, KF_FLAG_CREATE,
                KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderPath, SIGDN_FILESYSPATH, ShellLink,
            },
            WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
        },
    },
    core::{GUID, HSTRING, Interface, PCWSTR, PWSTR},
};

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn from_wide(buf: &[u16]) -> PathBuf {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    PathBuf::from(OsString::from_wide(&buf[..len]))
}

/// COM for the calling thread (apartment-threaded, as the Shell objects require).
pub struct ComGuard(bool);

impl ComGuard {
    pub fn new() -> Self {
        // SAFETY: plain COM initialisation for this thread, balanced in Drop when it succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        ComGuard(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx of this thread.
            unsafe { CoUninitialize() };
        }
    }
}

pub enum Folder {
    /// `%LOCALAPPDATA%\Programs`
    UserPrograms,
    /// Start menu `Programs` of the current user.
    StartMenuPrograms,
    Desktop,
    LocalAppData,
}

pub fn known_folder(folder: Folder) -> Option<PathBuf> {
    let (id, flags): (&GUID, _) = match folder {
        Folder::UserPrograms => (&FOLDERID_UserProgramFiles, KF_FLAG_CREATE),
        Folder::StartMenuPrograms => (&FOLDERID_Programs, KF_FLAG_DEFAULT),
        Folder::Desktop => (&FOLDERID_Desktop, KF_FLAG_DEFAULT),
        Folder::LocalAppData => (&FOLDERID_LocalAppData, KF_FLAG_DEFAULT),
    };
    // SAFETY: valid folder id; the returned buffer is copied, then freed with CoTaskMemFree.
    unsafe {
        let p = SHGetKnownFolderPath(id, flags, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.0 as *const c_void));
        Some(path)
    }
}

/// Creates (or replaces) a `.lnk`. The calling thread must hold a [`ComGuard`].
pub fn create_shortcut(lnk: &Path, target: &Path, workdir: &Path, description: &str) -> windows::core::Result<()> {
    // SAFETY: COM objects created and used on this thread only; all strings are HSTRINGs
    // that outlive the calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))?;
        link.SetWorkingDirectory(&HSTRING::from(workdir.as_os_str()))?;
        link.SetDescription(&HSTRING::from(description))?;
        link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true)
    }
}

/// Target path of a `.lnk`, if it can be read. The calling thread must hold a [`ComGuard`].
pub fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    // SAFETY: as in `create_shortcut`; `buf` is a writable buffer of the size passed.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let p = from_wide(&buf);
        (!p.as_os_str().is_empty()).then_some(p)
    }
}

// ---- registry (HKEY_CURRENT_USER only) ----------------------------------------------------

pub enum RegValue<'a> {
    Str(&'a str),
    Dword(u32),
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by this module and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn win32(e: windows::Win32::Foundation::WIN32_ERROR) -> windows::core::Result<()> {
    if e == ERROR_SUCCESS { Ok(()) } else { Err(windows::core::Error::from(e.to_hresult())) }
}

/// Creates `HKCU\<subkey>` and writes `values`.
pub fn reg_write(subkey: &str, values: &[(&str, RegValue)]) -> windows::core::Result<()> {
    let mut key = HKEY::default();
    let sub = wide(subkey);
    // SAFETY: valid NUL-terminated subkey; `key` receives an open handle closed by `Key`.
    win32(unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
    })?;
    let key = Key(key);
    for (name, value) in values {
        let n = wide(name);
        let (kind, bytes): (_, Vec<u8>) = match value {
            RegValue::Str(s) => (REG_SZ, wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()),
            RegValue::Dword(d) => (REG_DWORD, d.to_le_bytes().to_vec()),
        };
        // SAFETY: open key; `bytes` is the complete value data including the terminating NUL.
        win32(unsafe { RegSetValueExW(key.0, PCWSTR(n.as_ptr()), None, kind, Some(&bytes)) })?;
    }
    Ok(())
}

/// A REG_SZ value of `HKCU\<subkey>`.
pub fn reg_get_string(subkey: &str, name: &str) -> Option<String> {
    let (sub, n) = (wide(subkey), wide(name));
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: `buf` is writable for `size` bytes; RegGetValueW NUL-terminates REG_SZ data.
    let e = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    win32(e).ok()?;
    buf.truncate(size as usize / 2);
    Some(from_wide(&buf).to_string_lossy().into_owned())
}

pub fn reg_key_exists(subkey: &str) -> bool {
    let sub = wide(subkey);
    let mut key = HKEY::default();
    // SAFETY: read-only open; the handle is closed by `Key`.
    let e = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut key) };
    if e == ERROR_SUCCESS {
        drop(Key(key));
        true
    } else {
        false
    }
}

/// Deletes `HKCU\<subkey>` with all values and subkeys. A missing key is not an error.
pub fn reg_delete_tree(subkey: &str) -> windows::core::Result<()> {
    let sub = wide(subkey);
    // SAFETY: valid NUL-terminated subkey under HKCU.
    let e = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr())) };
    if e == ERROR_FILE_NOT_FOUND { Ok(()) } else { win32(e) }
}

// ---- processes (read-only) ----------------------------------------------------------------

/// Ids of running processes whose executable lies inside `dir`.
pub fn processes_in(dir: &Path) -> Vec<u32> {
    let prefix = crate::paths::comparable(dir);
    let mut out = Vec::new();
    // SAFETY: snapshot handle closed below; PROCESSENTRY32W sized as the API requires.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            if e.th32ProcessID != 0
                && let Some(image) = process_image(e.th32ProcessID)
                && crate::paths::is_inside(&crate::paths::normalize_for_compare(&image), &prefix)
            {
                out.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

fn process_image(pid: u32) -> Option<PathBuf> {
    // SAFETY: query-only handle, closed before returning; `buf` is writable for `len` chars.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(PathBuf::from(OsString::from_wide(&buf[..len as usize])))
    }
}

/// Waits up to `ms` for process `pid` to exit. True when it is gone.
pub fn wait_for_exit(pid: u32, ms: u32) -> bool {
    // SAFETY: synchronize-only handle, closed before returning.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let r = WaitForSingleObject(h, ms);
        let _ = CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

// ---- misc ---------------------------------------------------------------------------------

/// Free bytes for the current user on the volume of `path` (or its nearest existing parent).
pub fn free_space(path: &Path) -> Option<u64> {
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    let w = wide(p);
    let mut free = 0u64;
    // SAFETY: valid path; `free` is a writable u64.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Local date as YYYYMMDD (the format of the uninstall entry's InstallDate).
pub fn local_date() -> String {
    // SAFETY: no preconditions.
    let t = unsafe { GetLocalTime() };
    format!("{:04}{:02}{:02}", t.wYear, t.wMonth, t.wDay)
}

/// Native folder picker, opened at the nearest existing folder of `initial`. Modal to `owner`.
pub fn pick_folder(owner: Option<HWND>, initial: &Path, title: &str) -> Option<PathBuf> {
    // SAFETY: COM dialog used on the UI thread (COM initialised by GPUI); strings outlive the
    // calls; the result string is copied and freed with CoTaskMemFree.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST).ok()?;
        dialog.SetTitle(&HSTRING::from(title)).ok()?;
        let mut start = Some(initial);
        while let Some(p) = start {
            if p.is_dir() {
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p.as_os_str()), None) {
                    let _ = dialog.SetFolder(&item);
                }
                break;
            }
            start = p.parent();
        }
        dialog.Show(owner).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0 as *const c_void));
        Some(path)
    }
}

/// Windows 11 frame: rounded corners, dark system bits and a #2E2E2E hairline border.
pub fn style_window(hwnd: HWND) {
    let round = DWMWCP_ROUND;
    let dark: i32 = 1;
    let border: u32 = 0x002E2E2E; // COLORREF 0x00BBGGRR
    // SAFETY: valid window handle; each attribute points at a value of the documented size.
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const c_void, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const c_void, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const _ as *const c_void, 4);
    }
}

/// Last-resort error report when no window can be shown.
pub fn error_box(text: &str) {
    // SAFETY: HSTRINGs outlive the modal call.
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Unlisted Setup"), MB_OK | MB_ICONERROR);
    }
}

/// HWND of a GPUI window (through raw-window-handle; no unsafe needed to read it).
pub fn hwnd_of(window: &gpui::Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut c_void)),
        _ => None,
    }
}
