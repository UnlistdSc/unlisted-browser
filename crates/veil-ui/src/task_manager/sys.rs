//! Win32 process queries for the task manager. The only `unsafe` of the module.

use windows::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess,
};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};

use super::model::parse_unicode_string;

/// `ProcessCommandLineInformation`.
const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by OpenProcess/CreateToolhelp32Snapshot and is closed exactly once here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn filetime(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

/// (pid, parent pid) of every process.
pub(super) fn processes() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    // SAFETY: plain snapshot call; the handle is owned by `Handle` and closed on drop.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return out };
    let snapshot = Handle(snapshot);
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: `entry` is a valid PROCESSENTRY32W with dwSize set; `snapshot` is a live snapshot handle.
    let mut ok = unsafe { Process32FirstW(snapshot.0, &mut entry) }.is_ok();
    while ok {
        out.push((entry.th32ProcessID, entry.th32ParentProcessID));
        // SAFETY: same invariants as above.
        ok = unsafe { Process32NextW(snapshot.0, &mut entry) }.is_ok();
    }
    out
}

pub(super) struct Info {
    /// Creation time (FILETIME ticks).
    pub start: u64,
    /// Kernel + user time, 100 ns units.
    pub cpu_100ns: u64,
    pub private_bytes: u64,
    pub working_set: u64,
    pub command_line: Option<String>,
}

fn open(pid: u32, access: windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS) -> Option<Handle> {
    // SAFETY: OpenProcess has no memory preconditions; failure is reported as Err.
    unsafe { OpenProcess(access, false, pid) }.ok().map(Handle)
}

fn times(h: &Handle) -> Option<(u64, u64)> {
    let (mut creation, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: all four out-pointers refer to live FILETIME locals; `h` is an open process handle.
    unsafe { GetProcessTimes(h.0, &mut creation, &mut exit, &mut kernel, &mut user) }.ok()?;
    Some((filetime(creation), filetime(kernel) + filetime(user)))
}

fn command_line(h: &Handle) -> Option<String> {
    let mut buf: Vec<u8> = vec![0; 4096];
    for _ in 0..3 {
        let mut needed = 0u32;
        // SAFETY: `buf` is writable for `buf.len()` bytes and `needed` is a live u32; the handle has
        // PROCESS_QUERY_LIMITED_INFORMATION, which this information class requires.
        let status = unsafe {
            NtQueryInformationProcess(
                h.0,
                PROCESSINFOCLASS(PROCESS_COMMAND_LINE_INFORMATION),
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut needed,
            )
        };
        if status.is_ok() {
            return parse_unicode_string(&buf);
        }
        // STATUS_INFO_LENGTH_MISMATCH / STATUS_BUFFER_TOO_SMALL / STATUS_BUFFER_OVERFLOW.
        let too_small = matches!(status.0 as u32, 0xC000_0004 | 0xC000_0023 | 0x8000_0005);
        if too_small && needed as usize > buf.len() && (needed as usize) < 1 << 20 {
            buf.resize(needed as usize, 0);
        } else {
            return None;
        }
    }
    None
}

/// Memory, CPU time and optionally the command line of `pid`.
pub(super) fn query(pid: u32, want_command_line: bool) -> Option<Info> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (start, cpu_100ns) = times(&h)?;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: PROCESS_MEMORY_COUNTERS_EX begins with a PROCESS_MEMORY_COUNTERS, `cb` is its true size,
    // and the handle has PROCESS_QUERY_LIMITED_INFORMATION.
    unsafe {
        GetProcessMemoryInfo(h.0, (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), counters.cb).ok()?;
    }
    Some(Info {
        start,
        cpu_100ns,
        private_bytes: counters.PrivateUsage as u64,
        working_set: counters.WorkingSetSize as u64,
        command_line: if want_command_line { command_line(&h) } else { None },
    })
}

/// Terminates `pid` (exit code 1) only if its creation time still equals `start`,
/// so a reused pid is never killed by mistake.
pub(super) fn terminate(pid: u32, start: u64) -> Result<(), String> {
    let h = open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION).ok_or("The process is no longer available.")?;
    if times(&h).map(|t| t.0) != Some(start) {
        return Err("The process has already exited.".into());
    }
    // SAFETY: the handle has PROCESS_TERMINATE access and refers to the verified process.
    unsafe { TerminateProcess(h.0, 1) }.map_err(|e| e.to_string())
}

/// True when the window is shown and not minimised.
pub(super) fn is_visible(hwnd: isize) -> bool {
    let h = windows::Win32::Foundation::HWND(hwnd as *mut _);
    // SAFETY: both calls only read window state and accept any handle value.
    unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() }
}
