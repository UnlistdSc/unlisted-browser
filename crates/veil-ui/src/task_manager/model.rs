//! Pure task-manager logic: process kinds from command lines, descendant
//! filtering, CPU math, sorting and totals. No Win32 or GPUI types.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProcessKind {
    Browser,
    Renderer,
    Gpu,
    /// Utility process with a readable service name.
    Utility(String),
    /// Any other Chromium process type (crashpad handler, zygote, ...).
    Other(String),
    /// The command line could not be read.
    Unknown,
}

impl ProcessKind {
    pub fn label(&self) -> String {
        match self {
            ProcessKind::Browser => "Browser".into(),
            ProcessKind::Renderer => "Renderer".into(),
            ProcessKind::Gpu => "GPU".into(),
            ProcessKind::Utility(name) => name.clone(),
            ProcessKind::Other(t) => t.clone(),
            ProcessKind::Unknown => "Unknown".into(),
        }
    }

    /// Only renderers may be ended from the task manager.
    pub fn can_end(&self) -> bool {
        *self == ProcessKind::Renderer
    }
}

/// Value of `--name=value` in a command line (the flag must start a token).
fn flag_value<'a>(cmdline: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("--{name}=");
    let mut from = 0;
    while let Some(i) = cmdline[from..].find(&needle) {
        let at = from + i;
        let boundary = at == 0 || matches!(cmdline.as_bytes()[at - 1], b' ' | b'\t' | b'"');
        let rest = &cmdline[at + needle.len()..];
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        if boundary {
            let end = rest.find([' ', '\t', '"']).unwrap_or(rest.len());
            return Some(&rest[..end]);
        }
        from = at + needle.len();
    }
    None
}

fn utility_label(sub_type: Option<&str>) -> String {
    let Some(sub) = sub_type.filter(|s| !s.is_empty()) else { return "Utility".into() };
    match sub {
        "network.mojom.NetworkService" => "Network service".into(),
        "storage.mojom.StorageService" => "Storage service".into(),
        "audio.mojom.AudioService" => "Audio service".into(),
        "video_capture.mojom.VideoCaptureService" => "Video capture service".into(),
        "data_decoder.mojom.DataDecoderService" => "Data decoder".into(),
        other => format!("Utility ({})", other.rsplit('.').next().unwrap_or(other)),
    }
}

/// Process kind from its command line. `None` (unreadable) is `Unknown`; a
/// readable command line without `--type=` is the browser process.
pub(crate) fn parse_kind(cmdline: Option<&str>) -> ProcessKind {
    let Some(cmd) = cmdline else { return ProcessKind::Unknown };
    match flag_value(cmd, "type") {
        None => ProcessKind::Browser,
        Some("renderer") => ProcessKind::Renderer,
        Some("gpu-process") => ProcessKind::Gpu,
        Some("utility") => ProcessKind::Utility(utility_label(flag_value(cmd, "utility-sub-type"))),
        Some(other) => ProcessKind::Other(other.to_owned()),
    }
}

/// Decodes the `UNICODE_STRING` + trailing text that
/// `NtQueryInformationProcess(ProcessCommandLineInformation)` writes into `buf`
/// (x64 layout: u16 length, u16 max length, padding, pointer into `buf`).
pub(crate) fn parse_unicode_string(buf: &[u8]) -> Option<String> {
    if buf.len() < 16 {
        return None;
    }
    let len = usize::from(u16::from_ne_bytes([buf[0], buf[1]]));
    let ptr = usize::from_ne_bytes(buf[8..16].try_into().ok()?);
    let start = ptr.checked_sub(buf.as_ptr() as usize)?;
    let end = start.checked_add(len)?;
    if len % 2 != 0 || start < 16 || end > buf.len() {
        return None;
    }
    let units: Vec<u16> = (start..end).step_by(2).map(|i| u16::from_ne_bytes([buf[i], buf[i + 1]])).collect();
    String::from_utf16(&units).ok()
}

/// `root` and every process below it (by parent pid). Safe against parent loops
/// caused by reused pids.
pub(crate) fn descendants(root: u32, procs: &[(u32, u32)]) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(pid, parent) in procs {
        if pid != parent {
            children.entry(parent).or_default().push(pid);
        }
    }
    let mut seen = HashSet::from([root]);
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        for &c in children.get(&out[i]).into_iter().flatten() {
            if seen.insert(c) {
                out.push(c);
            }
        }
        i += 1;
    }
    out
}

/// CPU use as a percentage of total capacity (all logical CPUs) over `elapsed`,
/// from cumulative kernel+user time in 100 ns units.
pub(crate) fn cpu_percent(prev_100ns: u64, now_100ns: u64, elapsed: Duration, logical_cpus: usize) -> Option<f64> {
    if now_100ns < prev_100ns || logical_cpus == 0 || elapsed.is_zero() {
        return None;
    }
    let used_ns = (now_100ns - prev_100ns) as f64 * 100.0;
    let capacity_ns = elapsed.as_nanos() as f64 * logical_cpus as f64;
    Some((used_ns / capacity_ns * 100.0).clamp(0.0, 100.0))
}

#[derive(Clone, Debug)]
pub(crate) struct ProcRow {
    pub pid: u32,
    /// Process creation time (FILETIME); with the pid it identifies the process.
    pub start: u64,
    pub kind: ProcessKind,
    pub private_bytes: u64,
    pub working_set: u64,
    pub cpu: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortKey {
    Name,
    Private,
    WorkingSet,
    Cpu,
}

impl SortKey {
    /// Largest-first is the natural order for numbers; names start ascending.
    pub fn default_descending(self) -> bool {
        self != SortKey::Name
    }
}

pub(crate) fn sort_rows(rows: &mut [ProcRow], key: SortKey, descending: bool) {
    rows.sort_by(|a, b| {
        let ord = match key {
            SortKey::Name => a.kind.label().to_lowercase().cmp(&b.kind.label().to_lowercase()),
            SortKey::Private => a.private_bytes.cmp(&b.private_bytes),
            SortKey::WorkingSet => a.working_set.cmp(&b.working_set),
            SortKey::Cpu => a.cpu.unwrap_or(-1.0).partial_cmp(&b.cpu.unwrap_or(-1.0)).unwrap_or(Ordering::Equal),
        };
        (if descending { ord.reverse() } else { ord }).then(a.pid.cmp(&b.pid))
    });
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Totals {
    pub processes: usize,
    pub private_bytes: u64,
    pub working_set: u64,
    /// Sum over processes that have a CPU figure.
    pub cpu: f64,
}

pub(crate) fn totals(rows: &[ProcRow]) -> Totals {
    rows.iter().fold(Totals::default(), |mut t, r| {
        t.processes += 1;
        t.private_bytes += r.private_bytes;
        t.working_set += r.working_set;
        t.cpu += r.cpu.unwrap_or(0.0);
        t
    })
}

pub(crate) fn format_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 { format!("{:.2} GB", mb / 1024.0) } else { format!("{mb:.1} MB") }
}

pub(crate) fn format_cpu(cpu: Option<f64>) -> String {
    cpu.map_or_else(|| "\u{2014}".to_owned(), |c| format!("{c:.1} %"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_from_command_lines() {
        let exe = "\"C:\\Unlisted\\Unlisted.exe\"";
        assert_eq!(parse_kind(Some(&format!("{exe} --type=renderer --field-trial-handle=1"))), ProcessKind::Renderer);
        assert_eq!(parse_kind(Some(&format!("{exe} --type=gpu-process --x"))), ProcessKind::Gpu);
        assert_eq!(
            parse_kind(Some(&format!("{exe} --type=utility --utility-sub-type=network.mojom.NetworkService --y"))),
            ProcessKind::Utility("Network service".into())
        );
        assert_eq!(
            parse_kind(Some(&format!("{exe} --type=utility --utility-sub-type=storage.mojom.StorageService"))),
            ProcessKind::Utility("Storage service".into())
        );
        assert_eq!(parse_kind(Some(&format!("{exe} --type=utility"))), ProcessKind::Utility("Utility".into()));
        assert_eq!(
            parse_kind(Some(&format!("{exe} --type=utility --utility-sub-type=foo.mojom.BarService"))),
            ProcessKind::Utility("Utility (BarService)".into())
        );
        assert_eq!(parse_kind(Some(&format!("{exe} --type=crashpad-handler"))), ProcessKind::Other("crashpad-handler".into()));
        assert_eq!(parse_kind(Some(exe)), ProcessKind::Browser);
        assert_eq!(parse_kind(None), ProcessKind::Unknown);
        // A flag inside another argument's value is not a process type.
        assert_eq!(parse_kind(Some(&format!("{exe} --extra=--type=renderer"))), ProcessKind::Browser);
        assert_eq!(parse_kind(Some("Unlisted.exe --type=\"renderer\"")), ProcessKind::Renderer);
    }

    #[test]
    fn only_renderers_can_be_ended() {
        assert!(ProcessKind::Renderer.can_end());
        for k in [
            ProcessKind::Browser,
            ProcessKind::Gpu,
            ProcessKind::Utility("Network service".into()),
            ProcessKind::Other("zygote".into()),
            ProcessKind::Unknown,
        ] {
            assert!(!k.can_end(), "{k:?}");
        }
    }

    #[test]
    fn unicode_string_decoding() {
        // Build a buffer like the kernel does: header followed by text, pointer into the buffer.
        let text: Vec<u8> = "Unlisted.exe --type=renderer".encode_utf16().flat_map(u16::to_ne_bytes).collect();
        let mut buf = vec![0u8; 16 + text.len() + 2];
        let ptr = buf.as_ptr() as usize + 16;
        buf[0..2].copy_from_slice(&(text.len() as u16).to_ne_bytes());
        buf[2..4].copy_from_slice(&(text.len() as u16 + 2).to_ne_bytes());
        buf[8..16].copy_from_slice(&ptr.to_ne_bytes());
        buf[16..16 + text.len()].copy_from_slice(&text);
        assert_eq!(parse_unicode_string(&buf).as_deref(), Some("Unlisted.exe --type=renderer"));
        // A pointer outside the buffer, an odd length, or a short buffer is rejected.
        let mut bad = buf.clone();
        bad[8..16].copy_from_slice(&1usize.to_ne_bytes());
        assert_eq!(parse_unicode_string(&bad), None);
        let mut odd = buf.clone();
        odd[0..2].copy_from_slice(&3u16.to_ne_bytes());
        assert_eq!(parse_unicode_string(&odd), None);
        assert_eq!(parse_unicode_string(&buf[..8]), None);
        let mut long = buf.clone();
        long[0..2].copy_from_slice(&u16::MAX.to_ne_bytes());
        assert_eq!(parse_unicode_string(&long), None);
    }

    #[test]
    fn descendant_filtering() {
        // 1 -> 2 -> 4, 1 -> 3, 9 -> 10 (unrelated), 5 <-> 6 loop unrelated.
        let procs = [(1, 0), (2, 1), (3, 1), (4, 2), (9, 8), (10, 9), (5, 6), (6, 5)];
        let mut d = descendants(1, &procs);
        d.sort_unstable();
        assert_eq!(d, vec![1, 2, 3, 4]);
        assert_eq!(descendants(7, &procs), vec![7]);
        // A loop through the root terminates.
        let looped = [(1, 2), (2, 1), (3, 2)];
        let mut d = descendants(1, &looped);
        d.sort_unstable();
        assert_eq!(d, vec![1, 2, 3]);
        // A process that is its own parent is not a child of itself.
        assert_eq!(descendants(1, &[(1, 1)]), vec![1]);
    }

    #[test]
    fn cpu_math() {
        let s = |n| Duration::from_secs(n);
        // 1 s of CPU in a 2 s window on 4 CPUs = 12.5 % of capacity.
        let one_second = 10_000_000u64; // in 100 ns units
        assert_eq!(cpu_percent(0, one_second, s(2), 4), Some(12.5));
        assert_eq!(cpu_percent(5, 5, s(2), 4), Some(0.0));
        // One fully busy core on a single-CPU machine is 100 %, never more.
        assert_eq!(cpu_percent(0, 3 * one_second, s(2), 1), Some(100.0));
        assert_eq!(cpu_percent(10, 5, s(2), 4), None);
        assert_eq!(cpu_percent(0, 5, Duration::ZERO, 4), None);
        assert_eq!(cpu_percent(0, 5, s(2), 0), None);
    }

    fn row(pid: u32, kind: ProcessKind, private: u64, ws: u64, cpu: Option<f64>) -> ProcRow {
        ProcRow { pid, start: 0, kind, private_bytes: private, working_set: ws, cpu }
    }

    #[test]
    fn sorting_and_totals() {
        let mut rows = vec![
            row(1, ProcessKind::Browser, 100, 300, Some(1.0)),
            row(2, ProcessKind::Renderer, 500, 200, None),
            row(3, ProcessKind::Gpu, 300, 100, Some(5.0)),
        ];
        sort_rows(&mut rows, SortKey::Private, true);
        assert_eq!(rows.iter().map(|r| r.pid).collect::<Vec<_>>(), vec![2, 3, 1]);
        sort_rows(&mut rows, SortKey::Private, false);
        assert_eq!(rows.iter().map(|r| r.pid).collect::<Vec<_>>(), vec![1, 3, 2]);
        sort_rows(&mut rows, SortKey::WorkingSet, true);
        assert_eq!(rows.iter().map(|r| r.pid).collect::<Vec<_>>(), vec![1, 2, 3]);
        sort_rows(&mut rows, SortKey::Cpu, true);
        assert_eq!(rows.iter().map(|r| r.pid).collect::<Vec<_>>(), vec![3, 1, 2]);
        sort_rows(&mut rows, SortKey::Name, false);
        assert_eq!(rows.iter().map(|r| r.pid).collect::<Vec<_>>(), vec![1, 3, 2]);
        let t = totals(&rows);
        assert_eq!((t.processes, t.private_bytes, t.working_set), (3, 900, 600));
        assert_eq!(t.cpu, 6.0);
    }

    #[test]
    fn formatting() {
        assert_eq!(format_mb(0), "0.0 MB");
        assert_eq!(format_mb(150 * 1024 * 1024), "150.0 MB");
        assert_eq!(format_mb(2 * 1024 * 1024 * 1024), "2.00 GB");
        assert_eq!(format_cpu(None), "\u{2014}");
        assert_eq!(format_cpu(Some(3.12)), "3.1 %");
    }
}
