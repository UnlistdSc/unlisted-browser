//! Update mode: `Unlisted-Setup.exe --update --wait-pid <pid> [--launch]`, started by the browser
//! after it verified the download (see `crates/veil-update`).
//!
//! No Welcome step: the Installing screen opens at once, shows "Waiting for Unlisted to close…"
//! until the browser process (and its helper processes) have exited, then runs the normal
//! transactional install over the existing installation (rollback on failure or cancel) and,
//! with `--launch`, starts the new `Unlisted.exe` and exits. Nothing is ever terminated.
//!
//! An installed VEIL (the browser's old name, up to 0.4.6) updates through this mode too: its
//! updater downloads this setup, which then replaces the VEIL installation (`ops::InstallPlan::legacy`)
//! after VEIL and every process in its folder have exited.

use std::{
    ffi::OsString,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use async_channel::Sender;

use crate::{
    ops::{self, Event, Failure, FailureKind, InstallPlan},
    payload::Package,
    platform,
};

/// How long the browser gets to close before setup gives up.
pub const WAIT_TIMEOUT: Duration = Duration::from_secs(90);
/// How long helper processes (renderer, GPU) get to follow the main process.
const HELPERS_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateArgs {
    pub pid: Option<u32>,
    pub launch: bool,
}

impl UpdateArgs {
    /// `Some` when `--update` is present.
    pub fn parse(args: &[OsString]) -> Option<UpdateArgs> {
        if !args.iter().any(|a| a == "--update") {
            return None;
        }
        let pid = args
            .iter()
            .position(|a| a == "--wait-pid")
            .and_then(|i| args.get(i + 1))
            .and_then(|p| p.to_str()?.parse().ok());
        Some(UpdateArgs { pid, launch: args.iter().any(|a| a == "--launch") })
    }
}

/// Worker thread: wait for VEIL to close, then install. Ends with exactly one terminal event.
pub fn run(env: crate::paths::Env, pkg: Arc<Package>, plan: InstallPlan, args: UpdateArgs, tx: Sender<Event>, cancel: Arc<AtomicBool>) {
    // The browser runs from the install folder, or (updating from VEIL) from VEIL's folder.
    let folders: Vec<std::path::PathBuf> = plan.folders().into_iter().map(std::path::Path::to_path_buf).collect();
    match wait_for_close(&folders, args.pid, &cancel) {
        Wait::Closed => ops::install(env, pkg, plan, tx, cancel),
        Wait::Cancelled => {
            let _ = tx.send_blocking(Event::Cancelled);
        }
        Wait::TimedOut => {
            let busy = folders.iter().find(|d| !platform::processes_in(d).is_empty()).unwrap_or(&plan.dir);
            let f = Failure { kind: FailureKind::Running, detail: busy.display().to_string(), rolled_back: true };
            let _ = tx.send_blocking(Event::Failed(f));
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Wait {
    Closed,
    Cancelled,
    TimedOut,
}

fn wait_for_close(dirs: &[std::path::PathBuf], pid: Option<u32>, cancel: &AtomicBool) -> Wait {
    let start = Instant::now();
    if let Some(pid) = pid {
        // `wait_for_exit` also returns true when the process no longer exists.
        while !platform::wait_for_exit(pid, 200) {
            if cancel.load(Ordering::Relaxed) {
                return Wait::Cancelled;
            }
            if start.elapsed() > WAIT_TIMEOUT {
                return Wait::TimedOut;
            }
        }
    }
    let helpers = Instant::now();
    while dirs.iter().any(|d| !platform::processes_in(d).is_empty()) {
        if cancel.load(Ordering::Relaxed) {
            return Wait::Cancelled;
        }
        if helpers.elapsed() > HELPERS_TIMEOUT {
            return Wait::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Wait::Closed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &[&str]) -> Vec<OsString> {
        s.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_update_args() {
        assert_eq!(UpdateArgs::parse(&a(&[])), None);
        assert_eq!(UpdateArgs::parse(&a(&["--launch"])), None);
        assert_eq!(UpdateArgs::parse(&a(&["--update"])), Some(UpdateArgs { pid: None, launch: false }));
        assert_eq!(
            UpdateArgs::parse(&a(&["--update", "--wait-pid", "4242", "--launch"])),
            Some(UpdateArgs { pid: Some(4242), launch: true })
        );
        // A malformed pid is ignored rather than trusted.
        assert_eq!(UpdateArgs::parse(&a(&["--update", "--wait-pid", "x"])).unwrap().pid, None);
    }

    #[test]
    fn nothing_to_wait_for_returns_immediately() {
        let dir = std::env::temp_dir().join("veil-update-mode-no-such-dir");
        assert_eq!(wait_for_close(&[dir], None, &AtomicBool::new(false)), Wait::Closed);
    }

    #[test]
    fn waits_for_processes_in_every_folder() {
        // The test runner itself runs from the target folder: the second folder keeps the
        // wait going, so it ends only by cancel.
        let exe_dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let none = std::env::temp_dir().join("veil-update-mode-no-such-dir");
        assert_eq!(wait_for_close(&[none, exe_dir], None, &AtomicBool::new(true)), Wait::Cancelled);
    }

    #[test]
    fn cancel_during_wait() {
        // This process is alive for the whole test, so the wait can only end by cancel.
        let cancel = AtomicBool::new(true);
        let dir = std::env::temp_dir();
        assert_eq!(wait_for_close(&[dir], Some(std::process::id()), &cancel), Wait::Cancelled);
    }
}
