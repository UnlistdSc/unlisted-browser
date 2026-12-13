//! Install and uninstall, run on a worker thread. Progress goes to the UI as [`Event`]s.
//!
//! Install is transactional: files are extracted into a staging folder next to the target
//! and only moved into place once complete; the previous version is kept aside until
//! shortcuts and the uninstall entry are written. Cancel or any failure rolls back to the
//! exact previous state (journal below). The installer never terminates processes.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use async_channel::Sender;

use crate::{
    paths::{self, EXE, Env, MARKER, PRODUCT, UNINSTALLER},
    payload::{ExtractError, Package},
    platform::{self, ComGuard, RegValue},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Verifying,
    Copying,
    Finishing,
    Removing,
}

#[derive(Debug)]
pub enum Event {
    Phase(Phase),
    /// Bytes (install) or files (uninstall) done of total, and the current item.
    Progress { done: u64, total: u64, item: String },
    Finished(Outcome),
    Failed(Failure),
    /// Cancelled and rolled back; nothing changed.
    Cancelled,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub dir: PathBuf,
    /// Non-fatal problems the user should know about.
    pub warnings: Vec<String>,
    pub data_deleted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// VEIL is running from the target folder.
    Running,
    NotEmpty,
    NoSpace,
    NoAccess,
    InvalidFolder,
    Damaged,
    /// Files in use or another I/O problem.
    Other,
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub kind: FailureKind,
    pub detail: String,
    /// True when the system was restored to its previous state.
    pub rolled_back: bool,
}

impl Failure {
    fn new(kind: FailureKind, detail: impl Into<String>) -> Failure {
        Failure { kind, detail: detail.into(), rolled_back: true }
    }
}

#[derive(Clone, Debug)]
pub struct InstallPlan {
    pub dir: PathBuf,
    pub desktop_shortcut: bool,
    /// A VEIL installation (the browser's old name, D-040) to replace: moved aside in the same
    /// transaction as the install and deleted once Unlisted is in place, with its shortcuts and
    /// Installed apps entry. Its browsing data is not touched (the browser moves it).
    pub legacy: Option<PathBuf>,
}

impl InstallPlan {
    /// The VEIL folder to remove, when it is still a valid VEIL installation (marker + exe)
    /// and not the install folder itself.
    fn legacy_dir(&self) -> Option<&Path> {
        self.legacy.as_deref().filter(|l| {
            paths::is_legacy_install(l) && paths::normalize_for_compare(l) != paths::normalize_for_compare(&self.dir)
        })
    }

    /// Every folder whose processes must be gone before the install commits.
    pub fn folders(&self) -> Vec<&Path> {
        std::iter::once(self.dir.as_path()).chain(self.legacy_dir()).collect()
    }
}

/// Bytes kept free beyond the package size (CEF writes nothing into the install folder,
/// but a nearly full disk makes everything else fail too).
const SPACE_MARGIN: u64 = 64 * 1024 * 1024;

/// Retries a rename that fails transiently (antivirus scanners and the search indexer open
/// freshly written files for a moment).
fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for i in 0..12 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(50 * (i + 1)));
    }
    Err(last.unwrap())
}

fn remove_dir_retry(dir: &Path) -> std::io::Result<()> {
    let mut last = None;
    for i in 0..8 {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(100 * (i + 1)));
    }
    Err(last.unwrap())
}

/// Throttles progress events to ~60 per second.
struct Throttle {
    tx: Sender<Event>,
    last: Instant,
}

impl Throttle {
    fn send(&mut self, force: bool, e: impl FnOnce() -> Event) {
        if force || self.last.elapsed() >= Duration::from_millis(16) {
            self.last = Instant::now();
            let _ = self.tx.send_blocking(e());
        }
    }
}

/// Undo log of a running install.
#[derive(Default)]
struct Journal {
    created_dirs: Vec<PathBuf>,
    staging: Option<PathBuf>,
    /// Previous version moved aside: (aside, original).
    previous: Option<(PathBuf, PathBuf)>,
    /// The replaced VEIL installation moved aside: (aside, original).
    legacy: Option<(PathBuf, PathBuf)>,
    /// New install moved into place.
    placed: Option<PathBuf>,
    shortcuts: Vec<PathBuf>,
    uninstall_key: Option<String>,
}

impl Journal {
    fn rollback(&mut self) -> bool {
        let mut clean = true;
        for lnk in self.shortcuts.drain(..) {
            clean &= std::fs::remove_file(&lnk).is_ok();
        }
        if let Some(key) = self.uninstall_key.take() {
            clean &= platform::reg_delete_tree(&key).is_ok();
        }
        if let Some(dir) = self.placed.take() {
            clean &= remove_dir_retry(&dir).is_ok();
        }
        if let Some((aside, original)) = self.previous.take() {
            clean &= rename_retry(&aside, &original).is_ok();
        }
        if let Some((aside, original)) = self.legacy.take() {
            clean &= rename_retry(&aside, &original).is_ok();
        }
        if let Some(staging) = self.staging.take() {
            clean &= remove_dir_retry(&staging).is_ok();
        }
        for d in self.created_dirs.drain(..).rev() {
            let _ = std::fs::remove_dir(&d);
        }
        clean
    }
}

/// Creates `dir` and missing parents, remembering the ones it created.
fn create_dirs(dir: &Path, journal: &mut Journal) -> std::io::Result<()> {
    let mut missing = Vec::new();
    let mut p = Some(dir);
    while let Some(d) = p {
        if d.exists() {
            break;
        }
        missing.push(d.to_path_buf());
        p = d.parent();
    }
    for d in missing.into_iter().rev() {
        std::fs::create_dir(&d)?;
        journal.created_dirs.push(d);
    }
    Ok(())
}

fn io_failure(context: &str, e: &std::io::Error) -> Failure {
    let kind = match e.kind() {
        std::io::ErrorKind::PermissionDenied => FailureKind::NoAccess,
        std::io::ErrorKind::StorageFull => FailureKind::NoSpace,
        _ => FailureKind::Other,
    };
    Failure::new(kind, format!("{context}: {e}"))
}

/// Checks that do not change anything. Also run by the UI before it starts the worker.
pub fn precheck_install(env: &Env, plan: &InstallPlan, needed: u64) -> Result<(), Failure> {
    let dir = &plan.dir;
    if !dir.is_absolute() || dir.parent().is_none() || paths::is_protected(dir) {
        return Err(Failure::new(FailureKind::InvalidFolder, dir.display().to_string()));
    }
    if dir.exists() {
        if !dir.is_dir() {
            return Err(Failure::new(FailureKind::InvalidFolder, dir.display().to_string()));
        }
        let empty = std::fs::read_dir(dir).map(|mut r| r.next().is_none()).unwrap_or(false);
        if !empty && !paths::is_veil_install(dir) {
            return Err(Failure::new(FailureKind::NotEmpty, dir.display().to_string()));
        }
    }
    for d in plan.folders() {
        if !platform::processes_in(d).is_empty() {
            return Err(Failure::new(FailureKind::Running, d.display().to_string()));
        }
    }
    if let Some(free) = platform::free_space(dir) {
        // An update replaces files in place, but needs room for the new copy first.
        if free < needed + SPACE_MARGIN {
            return Err(Failure::new(
                FailureKind::NoSpace,
                format!("{} needed, {} available", paths::human_bytes(needed + SPACE_MARGIN), paths::human_bytes(free)),
            ));
        }
    }
    let _ = env;
    Ok(())
}

pub fn install(env: Env, pkg: Arc<Package>, plan: InstallPlan, tx: Sender<Event>, cancel: Arc<AtomicBool>) {
    let _com = ComGuard::new();
    let mut journal = Journal::default();
    let result = install_inner(&env, &pkg, &plan, &tx, &cancel, &mut journal);
    let event = match result {
        Ok(outcome) => Event::Finished(outcome),
        Err(InstallStop::Cancelled) => {
            journal.rollback();
            Event::Cancelled
        }
        Err(InstallStop::Failed(mut f)) => {
            f.rolled_back = journal.rollback();
            Event::Failed(f)
        }
    };
    let _ = tx.send_blocking(event);
}

enum InstallStop {
    Cancelled,
    Failed(Failure),
}

impl From<Failure> for InstallStop {
    fn from(f: Failure) -> Self {
        InstallStop::Failed(f)
    }
}

fn install_inner(
    env: &Env,
    pkg: &Package,
    plan: &InstallPlan,
    tx: &Sender<Event>,
    cancel: &AtomicBool,
    journal: &mut Journal,
) -> Result<Outcome, InstallStop> {
    let mut throttle = Throttle { tx: tx.clone(), last: Instant::now() - Duration::from_secs(1) };
    let dir = plan.dir.clone();
    let total = pkg.index.total;
    precheck_install(env, plan, total)?;
    let parent = dir.parent().expect("checked in precheck").to_path_buf();

    // 1. Verify the package before writing anything.
    let _ = tx.send_blocking(Event::Phase(Phase::Verifying));
    pkg.verify(cancel, |done, of| throttle.send(false, || Event::Progress { done, total: of, item: String::new() }))
        .map_err(|e| extract_stop(e, &dir))?;

    // 2. Extract into a staging folder beside the target (same volume: the final move is a
    //    rename, so the install folder is never half-written).
    create_dirs(&parent, journal).map_err(|e| io_failure("creating the folder", &e))?;
    let pid = std::process::id();
    let staging = parent.join(format!(".{PRODUCT}-setup-{pid}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir(&staging).map_err(|e| io_failure(&format!("creating {}", staging.display()), &e))?;
    journal.staging = Some(staging.clone());

    let _ = tx.send_blocking(Event::Phase(Phase::Copying));
    throttle.send(true, || Event::Progress { done: 0, total, item: String::new() });
    pkg.extract(&staging, cancel, |done, item| {
        throttle.send(done == total, || Event::Progress { done, total, item: item.to_string() })
    })
    .map_err(|e| extract_stop(e, &dir))?;
    let exe = std::env::current_exe().map_err(|e| io_failure("locating setup", &e))?;
    Package::write_stub(&exe, pkg.footer.offset, &staging.join(UNINSTALLER))
        .map_err(|e| io_failure("writing the uninstaller", &e))?;
    std::fs::write(staging.join(MARKER), paths::marker_text(&pkg.index.version, &platform::local_date()))
        .map_err(|e| io_failure("writing the install marker", &e))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InstallStop::Cancelled);
    }

    // 3. Commit. Not cancellable from here on (it takes well under a second).
    let _ = tx.send_blocking(Event::Phase(Phase::Finishing));
    for d in plan.folders() {
        if !platform::processes_in(d).is_empty() {
            return Err(Failure::new(FailureKind::Running, d.display().to_string()).into());
        }
    }
    // The VEIL installation this replaces moves aside first (same transaction: restored on
    // failure). A file in use there fails the whole install, changing nothing.
    let legacy = plan.legacy_dir().map(Path::to_path_buf);
    if let Some(old) = &legacy {
        let old_parent = old.parent().ok_or_else(|| Failure::new(FailureKind::InvalidFolder, old.display().to_string()))?;
        let aside = old_parent.join(format!(".{}-replaced-{pid}", paths::legacy::PRODUCT));
        let _ = std::fs::remove_dir_all(&aside);
        rename_retry(old, &aside).map_err(|e| {
            let f = io_failure(&format!("replacing VEIL in {} (files in use?)", old.display()), &e);
            // A file in use: the "Close VEIL" screen names the folder.
            if matches!(f.kind, FailureKind::Other | FailureKind::NoAccess) {
                Failure::new(FailureKind::Running, old.display().to_string())
            } else {
                f
            }
        })?;
        journal.legacy = Some((aside, old.clone()));
    }
    if dir.exists() {
        let aside = parent.join(format!(".{PRODUCT}-previous-{pid}"));
        let _ = std::fs::remove_dir_all(&aside);
        rename_retry(&dir, &aside).map_err(|e| {
            let mut f = io_failure("replacing the previous version (files in use?)", &e);
            if f.kind == FailureKind::Other {
                f.kind = FailureKind::Running;
            }
            f
        })?;
        journal.previous = Some((aside, dir.clone()));
    }
    rename_retry(&staging, &dir).map_err(|e| io_failure("moving files into place", &e))?;
    journal.staging = None;
    journal.placed = Some(dir.clone());

    // Shortcuts.
    let target = dir.join(EXE);
    let mut shortcut_dirs = Vec::new();
    if let Some(start) = env.start_menu_dir() {
        shortcut_dirs.push(start);
    }
    let desktop_lnk = env.desktop_dir().map(|d| d.join(env.shortcut_name()));
    if plan.desktop_shortcut && let Some(d) = env.desktop_dir() {
        shortcut_dirs.push(d);
    }
    for d in shortcut_dirs {
        std::fs::create_dir_all(&d).map_err(|e| io_failure("creating the shortcut folder", &e))?;
        let lnk = d.join(env.shortcut_name());
        let existed = lnk.exists();
        platform::create_shortcut(&lnk, &target, &dir, "Unlisted, a private browser")
            .map_err(|e| Failure::new(FailureKind::Other, format!("creating {}: {e}", lnk.display())))?;
        if !existed {
            journal.shortcuts.push(lnk);
        }
    }

    // Apps > Installed apps entry.
    let key = env.uninstall_key();
    let fresh_key = !platform::reg_key_exists(&key);
    let size_kb = u32::try_from(total.div_ceil(1024)).unwrap_or(u32::MAX);
    let dir_s = dir.display().to_string();
    let icon = format!("{},0", target.display());
    let uninstall = format!("\"{}\" --uninstall", dir.join(UNINSTALLER).display());
    let date = platform::local_date();
    platform::reg_write(
        &key,
        &[
            ("DisplayName", RegValue::Str(env.display_name())),
            ("DisplayVersion", RegValue::Str(&pkg.index.version)),
            ("Publisher", RegValue::Str(PRODUCT)),
            ("DisplayIcon", RegValue::Str(&icon)),
            ("InstallLocation", RegValue::Str(&dir_s)),
            ("InstallDate", RegValue::Str(&date)),
            ("EstimatedSize", RegValue::Dword(size_kb)),
            ("UninstallString", RegValue::Str(&uninstall)),
            ("NoModify", RegValue::Dword(1)),
            ("NoRepair", RegValue::Dword(1)),
        ],
    )
    .map_err(|e| Failure::new(FailureKind::Other, format!("writing the uninstall entry: {e}")))?;
    if fresh_key {
        journal.uninstall_key = Some(key);
    }

    // Done: drop the undo information and the previous version.
    let mut warnings = Vec::new();
    if let Some((aside, _)) = journal.previous.take()
        && remove_dir_retry(&aside).is_err()
    {
        warnings.push(format!("The previous version could not be fully removed from {}.", aside.display()));
    }
    if let Some((aside, original)) = journal.legacy.take() {
        finish_legacy(env, &original, &aside, &target, &mut warnings);
    }
    // An update without the desktop option removes an earlier desktop shortcut of ours.
    if !plan.desktop_shortcut
        && let Some(lnk) = desktop_lnk
        && lnk.exists()
        && platform::shortcut_target(&lnk).is_some_and(|t| paths::comparable(&t) == paths::comparable(&target))
    {
        let _ = std::fs::remove_file(&lnk);
    }
    journal.created_dirs.clear();
    journal.shortcuts.clear();
    journal.uninstall_key = None;
    journal.placed = None;
    Ok(Outcome { dir, warnings, data_deleted: false })
}

/// After Unlisted is in place: removes what VEIL's setup created for the installation now in
/// `aside` (formerly `original`): its shortcuts (only those pointing into that folder), its
/// Installed apps entry (only when it names that folder) and its files. A default-browser
/// registration (D-020) that started VEIL's exe is moved to the new exe, so links keep opening.
/// Nothing here is fatal: Unlisted already works; problems become warnings.
fn finish_legacy(env: &Env, original: &Path, aside: &Path, new_exe: &Path, warnings: &mut Vec<String>) {
    let old_exe = paths::comparable(&original.join(paths::legacy::EXE));
    for d in [env.start_menu_dir(), env.desktop_dir()].into_iter().flatten() {
        let lnk = d.join(env.legacy_shortcut_name());
        if lnk.exists()
            && platform::shortcut_target(&lnk).is_none_or(|t| paths::comparable(&t) == old_exe)
            && std::fs::remove_file(&lnk).is_err()
        {
            warnings.push(format!("The old shortcut {} could not be removed.", lnk.display()));
        }
    }
    let key = env.legacy_uninstall_key();
    let names_it = platform::reg_get_string(&key, "InstallLocation")
        .is_none_or(|l| paths::comparable(Path::new(&l)) == paths::comparable(original));
    if platform::reg_key_exists(&key) && names_it && let Err(e) = platform::reg_delete_tree(&key) {
        warnings.push(format!("VEIL's Installed apps entry could not be removed ({e})."));
    }
    // Same names as the uninstaller: a test environment only touches its own keys.
    let names = if env.is_test() {
        veil_platform::default_browser::Names::new("-InstallerTest")
    } else {
        veil_platform::default_browser::Names::from_env()
    };
    let old_dir = paths::comparable(original);
    if veil_platform::default_browser::registered_exe(&names)
        .is_some_and(|exe| paths::is_inside(&paths::comparable(&exe), &old_dir))
        && let Err(e) = veil_platform::default_browser::register_as(new_exe, &names)
    {
        warnings.push(format!("Unlisted could not take over VEIL's default-browser registration ({e})."));
    }
    if remove_dir_retry(aside).is_err() {
        warnings.push(format!("VEIL's old program files could not be fully removed from {}.", aside.display()));
    }
}

fn extract_stop(e: ExtractError, dir: &Path) -> InstallStop {
    match e {
        ExtractError::Cancelled => InstallStop::Cancelled,
        ExtractError::Package(p) => InstallStop::Failed(Failure::new(FailureKind::Damaged, p.to_string())),
        ExtractError::Write { path, error } => {
            let rel = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut f = io_failure(&format!("writing {rel} to {}", dir.display()), &error);
            // ERROR_DISK_FULL / ERROR_HANDLE_DISK_FULL
            if matches!(error.raw_os_error(), Some(112) | Some(39)) {
                f.kind = FailureKind::NoSpace;
            }
            InstallStop::Failed(f)
        }
    }
}

/// Starts the installed browser, detached. Test mode keeps it on its own test profile.
pub fn launch(env: &Env, dir: &Path) -> std::io::Result<()> {
    let mut cmd = Command::new(dir.join(EXE));
    cmd.current_dir(dir);
    if env.is_test()
        && let Some(data) = env.user_data_dir()
    {
        cmd.env("VEIL_USER_DATA", data);
    }
    cmd.spawn().map(|_| ())
}

// ---- uninstall ----------------------------------------------------------------------------

pub fn precheck_uninstall(dir: &Path) -> Result<(), Failure> {
    if !paths::is_veil_install(dir) {
        return Err(Failure::new(FailureKind::InvalidFolder, dir.display().to_string()));
    }
    if !platform::processes_in(dir).is_empty() {
        return Err(Failure::new(FailureKind::Running, dir.display().to_string()));
    }
    Ok(())
}

pub fn uninstall(env: Env, dir: PathBuf, delete_data: bool, tx: Sender<Event>) {
    let _com = ComGuard::new();
    let event = match uninstall_inner(&env, &dir, delete_data, &tx) {
        Ok(o) => Event::Finished(o),
        Err(f) => Event::Failed(f),
    };
    let _ = tx.send_blocking(event);
}

fn count_files(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| if e.file_type().is_ok_and(|t| t.is_dir()) { count_files(&e.path()) } else { 1 })
                .sum()
        })
        .unwrap_or(0)
}

/// Deletes the contents of `dir` file by file (reporting progress), then the folder.
fn remove_tree(dir: &Path, done: &mut u64, total: u64, throttle: &mut Throttle) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            remove_tree(&path, done, total, throttle)?;
        } else {
            let mut r = std::fs::remove_file(&path);
            if r.is_err() {
                // Read-only files (rare) cannot be deleted directly.
                if let Ok(meta) = std::fs::metadata(&path) {
                    let mut perm = meta.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    perm.set_readonly(false);
                    let _ = std::fs::set_permissions(&path, perm);
                }
                r = std::fs::remove_file(&path);
            }
            r?;
            *done += 1;
            let item = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            throttle.send(*done == total, || Event::Progress { done: *done, total, item });
        }
    }
    std::fs::remove_dir(dir)
}

fn uninstall_inner(env: &Env, dir: &Path, delete_data: bool, tx: &Sender<Event>) -> Result<Outcome, Failure> {
    precheck_uninstall(dir)?;
    let mut throttle = Throttle { tx: tx.clone(), last: Instant::now() - Duration::from_secs(1) };
    let _ = tx.send_blocking(Event::Phase(Phase::Removing));
    let mut warnings = Vec::new();

    // Move the folder aside first: this fails as a whole (nothing deleted yet) if any file
    // is still in use, instead of leaving a half-removed install behind.
    let parent = dir.parent().ok_or_else(|| Failure::new(FailureKind::InvalidFolder, dir.display().to_string()))?;
    let aside = parent.join(format!(".{PRODUCT}-uninstall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&aside);
    rename_retry(dir, &aside).map_err(|e| {
        let mut f = io_failure("removing Unlisted (files in use?)", &e);
        if f.kind == FailureKind::Other {
            f.kind = FailureKind::Running;
        }
        f
    })?;

    // From here on the install is gone; failures below are reported as warnings.
    let target = dir.join(EXE);
    for d in [env.start_menu_dir(), env.desktop_dir()].into_iter().flatten() {
        let lnk = d.join(env.shortcut_name());
        // Only our own shortcut (pointing into the removed folder) is deleted.
        if lnk.exists()
            && platform::shortcut_target(&lnk).is_none_or(|t| paths::comparable(&t) == paths::comparable(&target))
            && std::fs::remove_file(&lnk).is_err()
        {
            warnings.push(format!("The shortcut {} could not be removed.", lnk.display()));
        }
    }
    if let Err(e) = platform::reg_delete_tree(&env.uninstall_key()) {
        warnings.push(format!("The Installed apps entry could not be removed ({e})."));
    }

    // The per-user browser registration (D-020). A test environment only ever touches its own
    // "-InstallerTest" keys, never the real VEIL registration.
    let names = if env.is_test() {
        veil_platform::default_browser::Names::new("-InstallerTest")
    } else {
        veil_platform::default_browser::Names::from_env()
    };
    if let Err(e) = veil_platform::default_browser::unregister_as(&names) {
        warnings.push(format!("The default-browser registration could not be removed ({e})."));
    }

    let total = count_files(&aside).max(1);
    let mut done = 0;
    if let Err(e) = remove_tree(&aside, &mut done, total, &mut throttle).or_else(|_| remove_dir_retry(&aside)) {
        warnings.push(format!("Some files could not be deleted from {} ({e}).", aside.display()));
    }

    let mut data_deleted = false;
    if delete_data {
        // Unlisted's folder, and VEIL's if the browser has not moved it yet (D-040).
        let folders: Vec<PathBuf> = [env.user_data_dir(), env.legacy_user_data_dir()].into_iter().flatten().collect();
        data_deleted = true;
        for data in folders.iter().filter(|d| d.exists()) {
            match remove_dir_retry(data) {
                Ok(()) => {
                    // `%LOCALAPPDATA%\Unlisted` (or `Veil`) itself, if nothing else is in it.
                    if let Some(p) = data.parent() {
                        let _ = std::fs::remove_dir(p.join("updates"));
                        let _ = std::fs::remove_dir(p);
                    }
                }
                Err(e) => {
                    data_deleted = false;
                    warnings.push(format!("Your browsing data in {} could not be fully deleted ({e}).", data.display()));
                }
            }
        }
    }
    Ok(Outcome { dir: dir.to_path_buf(), warnings, data_deleted })
}

// ---- uninstaller self-removal ---------------------------------------------------------------

/// Copies the uninstaller to a private temp folder and restarts it from there, so the
/// install folder (which contains the running uninstall.exe) can be deleted completely.
/// Returns true when the copy took over and this process should exit.
pub fn relaunch_from_temp(dir: &Path) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let temp = std::env::temp_dir().join(format!("{PRODUCT}-uninstall-{}", std::process::id()));
    let copy = temp.join(UNINSTALLER);
    if std::fs::create_dir_all(&temp).is_err() || std::fs::copy(&exe, &copy).is_err() {
        return false;
    }
    let spawned = Command::new(&copy)
        .arg("--uninstall")
        .arg("--from")
        .arg(dir)
        .arg("--wait-pid")
        .arg(std::process::id().to_string())
        .current_dir(&temp)
        .spawn()
        .is_ok();
    if !spawned {
        let _ = std::fs::remove_dir_all(&temp);
    }
    spawned
}

/// Deletes this temporary uninstaller copy after the process exits. A running exe cannot
/// delete itself, so a hidden PowerShell waits for this process id, then removes the temp
/// folder. Best effort: if PowerShell is unavailable the copy stays in %TEMP%.
pub fn schedule_temp_cleanup() {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    // Only ever a folder this program created in %TEMP%.
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = paths::normalize_for_compare(&std::env::temp_dir());
    if !name.starts_with(&format!("{PRODUCT}-uninstall-")) || !paths::is_inside(&paths::normalize_for_compare(dir), &temp) {
        return;
    }
    let quoted = dir.display().to_string().replace('\'', "''");
    let script = format!(
        "Wait-Process -Id {} -ErrorAction SilentlyContinue; Remove-Item -LiteralPath '{quoted}' -Recurse -Force -ErrorAction SilentlyContinue",
        std::process::id()
    );
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let ps = system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let _ = Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .current_dir(&system)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}
