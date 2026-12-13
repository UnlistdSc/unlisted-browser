//! Windows integration (D-020): per-user default-browser registration (HKCU only, never
//! HKLM) and the hand-off to Windows' Default apps page. See docs/SECURITY.md.

pub mod default_browser {
    use std::path::Path;

    /// Where VEIL stands as the system browser.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum DefaultStatus {
        /// VEIL is the current handler for http and https.
        Default,
        /// Registered as a browser (appears in Windows' Default apps) but not chosen.
        Registered,
        /// Not registered (e.g. a portable/dev build).
        NotRegistered,
    }

    /// Environment variable that renames every key VEIL writes (`-Test` gives the app name
    /// `VEIL-Test` and the ProgID `VEILHTML-Test`), so tests never touch the real
    /// registration. Only `[A-Za-z0-9_-]` up to 32 characters is accepted; anything else is
    /// ignored.
    pub const TEST_SUFFIX_ENV: &str = "VEIL_PLATFORM_TEST_SUFFIX";

    /// What Windows shows for the browser (Default apps, "Open with"). D-040: the browser is
    /// called Unlisted.
    pub const DISPLAY_NAME: &str = "Unlisted";

    /// Every registry name derived from the (optional) test suffix.
    ///
    /// The key names keep the VEIL-era `VEIL` / `VEILHTML` on purpose (D-040): Windows ties the
    /// user's choice of default browser (`UserChoice`) to the ProgID, so a new ProgID would drop
    /// that choice on every installed copy. Users never see these names; they see
    /// [`DISPLAY_NAME`] and the descriptions.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Names {
        /// Display name and `StartMenuInternet` / `RegisteredApplications` entry (`VEIL`).
        pub app: String,
        /// ProgID for URLs and documents (`VEILHTML`).
        pub prog_id: String,
    }

    impl Names {
        pub fn new(suffix: &str) -> Self {
            Self { app: format!("VEIL{suffix}"), prog_id: format!("VEILHTML{suffix}") }
        }

        pub fn from_env() -> Self {
            Self::new(&suffix_from(std::env::var(TEST_SUFFIX_ENV).ok().as_deref()))
        }

        /// `Software\Classes\<ProgID>` (relative to HKCU).
        pub fn prog_id_key(&self) -> String {
            format!(r"Software\Classes\{}", self.prog_id)
        }

        /// `Software\Clients\StartMenuInternet\<app>`.
        pub fn client_key(&self) -> String {
            format!(r"Software\Clients\StartMenuInternet\{}", self.app)
        }

        pub fn capabilities_key(&self) -> String {
            format!(r"{}\Capabilities", self.client_key())
        }
    }

    /// Validates a suffix taken from the environment.
    pub fn suffix_from(raw: Option<&str>) -> String {
        match raw {
            Some(s) if !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') => {
                s.to_string()
            }
            _ => String::new(),
        }
    }

    /// One registry value: key (relative to HKCU), value name (`""` = default) and data.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Entry {
        pub key: String,
        pub name: String,
        pub data: String,
    }

    fn entry(key: impl Into<String>, name: &str, data: impl Into<String>) -> Entry {
        Entry { key: key.into(), name: name.into(), data: data.into() }
    }

    /// `"exe"` with quotes around the path (no other processing: the path is a file path).
    pub fn quoted(exe: &Path) -> String {
        format!("\"{}\"", exe.display())
    }

    /// Everything `register` writes besides the `RegisteredApplications` pointer. Pure.
    ///
    /// The ProgID command is `"exe" --single-argument %1`: Windows substitutes `%1` verbatim
    /// and VEIL treats everything after `--single-argument` as one address, so a link with
    /// spaces or quotes cannot add switches (same approach as Chrome).
    pub fn entries(exe: &Path, names: &Names) -> Vec<Entry> {
        let q = quoted(exe);
        let icon = format!("{q},0");
        let prog = names.prog_id_key();
        let client = names.client_key();
        let caps = names.capabilities_key();
        let mut v = vec![
            entry(&prog, "", "Unlisted HTML Document"),
            entry(&prog, "FriendlyTypeName", "Unlisted HTML Document"),
            entry(&prog, "URL Protocol", ""),
            entry(format!(r"{prog}\DefaultIcon"), "", icon.clone()),
            entry(format!(r"{prog}\shell\open\command"), "", format!("{q} --single-argument %1")),
            entry(&client, "", DISPLAY_NAME),
            entry(format!(r"{client}\DefaultIcon"), "", icon.clone()),
            entry(format!(r"{client}\shell\open\command"), "", q),
            entry(&caps, "ApplicationName", DISPLAY_NAME),
            entry(&caps, "ApplicationDescription", "Unlisted, a privacy-first web browser"),
            entry(&caps, "ApplicationIcon", icon),
        ];
        for scheme in ["http", "https"] {
            v.push(entry(format!(r"{caps}\URLAssociations"), scheme, names.prog_id.clone()));
        }
        for ext in [".htm", ".html", ".pdf"] {
            v.push(entry(format!(r"{caps}\FileAssociations"), ext, names.prog_id.clone()));
        }
        v
    }

    /// `RegisteredApplications` value name and data for `names`.
    pub fn registered_app_value(names: &Names) -> (String, String) {
        (names.app.clone(), names.capabilities_key())
    }

    /// Extracts the executable path from a `"path" args` or `path args` command line.
    pub fn exe_of_command(cmd: &str) -> Option<String> {
        let c = cmd.trim();
        if let Some(rest) = c.strip_prefix('"') {
            let end = rest.find('"')?;
            let p = &rest[..end];
            return (!p.is_empty()).then(|| p.to_string());
        }
        let end = c.to_ascii_lowercase().find(".exe").map(|i| i + 4)?;
        Some(c[..end].to_string())
    }

    pub fn status() -> DefaultStatus {
        imp::status(&Names::from_env())
    }

    /// Registers `exe` as a browser for the current user (StartMenuInternet, Capabilities,
    /// RegisteredApplications, ProgIDs for http/https/.html/.htm/.pdf). Idempotent.
    pub fn register(exe: &Path) -> std::io::Result<()> {
        imp::register(exe, &Names::from_env())
    }

    /// Removes everything `register` wrote. Idempotent.
    pub fn unregister() -> std::io::Result<()> {
        imp::unregister(&Names::from_env())
    }

    /// Like [`register`] with explicit names (tests).
    pub fn register_as(exe: &Path, names: &Names) -> std::io::Result<()> {
        imp::register(exe, names)
    }

    /// Like [`unregister`] with explicit names (tests, installer test root).
    pub fn unregister_as(names: &Names) -> std::io::Result<()> {
        imp::unregister(names)
    }

    /// Like [`status`] with explicit names (tests).
    pub fn status_as(names: &Names) -> DefaultStatus {
        imp::status(names)
    }

    /// True when any key `register` writes still exists (tests / cleanup proof).
    pub fn any_key_exists(names: &Names) -> bool {
        imp::any_key_exists(names)
    }

    /// The executable an existing registration starts (`StartMenuInternet\<app>\shell\open\command`),
    /// if any. The installer uses it to move a registration to a new program folder.
    pub fn registered_exe(names: &Names) -> Option<std::path::PathBuf> {
        imp::registered_exe(names)
    }

    /// Opens Windows' Default apps page for VEIL (Windows 11 does not let apps set
    /// themselves as default; the user confirms there). Returns false if it could not open.
    pub fn open_default_apps_settings() -> bool {
        imp::open_default_apps_settings(&Names::from_env())
    }

    #[cfg(windows)]
    mod imp {
        use std::path::Path;

        use windows::{
            Win32::{
                Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR},
                System::{
                    Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize},
                    Registry::{
                        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ,
                        RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW,
                        RegOpenKeyExW, RegSetValueExW,
                    },
                },
                UI::{
                    Shell::{
                        AL_EFFECTIVE, ApplicationAssociationRegistration, AT_URLPROTOCOL, IApplicationAssociationRegistration,
                        SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW,
                    },
                    WindowsAndMessaging::SW_SHOWNORMAL,
                },
            },
            core::{HSTRING, PCWSTR},
        };

        use super::{DefaultStatus, Entry, Names, entries, exe_of_command, registered_app_value};

        const REGISTERED_APPS: &str = r"Software\RegisteredApplications";

        fn check(code: WIN32_ERROR) -> std::io::Result<()> {
            if code == ERROR_SUCCESS { Ok(()) } else { Err(std::io::Error::from_raw_os_error(code.0 as i32)) }
        }

        /// Open HKCU subkey, closed on drop.
        struct Key(HKEY);

        impl Key {
            fn create(path: &str) -> std::io::Result<Key> {
                let mut h = HKEY::default();
                // SAFETY: `path` outlives the call; `h` is a valid out-pointer; the handle is
                // closed in Drop.
                let code = unsafe {
                    RegCreateKeyExW(
                        HKEY_CURRENT_USER,
                        &HSTRING::from(path),
                        None,
                        PCWSTR::null(),
                        REG_OPTION_NON_VOLATILE,
                        KEY_WRITE,
                        None,
                        &mut h,
                        None,
                    )
                };
                check(code).map(|_| Key(h))
            }

            fn open(path: &str, access: REG_SAM_FLAGS) -> Option<Key> {
                let mut h = HKEY::default();
                // SAFETY: as in `create`.
                let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, access, &mut h) };
                (code == ERROR_SUCCESS).then_some(Key(h))
            }

            fn set(&self, name: &str, data: &str) -> std::io::Result<()> {
                let wide: Vec<u16> = data.encode_utf16().chain(std::iter::once(0)).collect();
                // SAFETY: the byte slice covers exactly the NUL-terminated UTF-16 buffer.
                let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
                // SAFETY: valid open key, NUL-terminated name from HSTRING, REG_SZ data as above.
                let code = unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, REG_SZ, Some(bytes)) };
                check(code)
            }

            fn get(&self, name: &str) -> Option<String> {
                let mut len: u32 = 0;
                // SAFETY: size query with a null data pointer; `len` is a valid out-pointer.
                let code = unsafe {
                    RegGetValueW(self.0, PCWSTR::null(), &HSTRING::from(name), RRF_RT_REG_SZ, None, None, Some(&mut len))
                };
                if code != ERROR_SUCCESS || len < 2 {
                    return None;
                }
                let mut buf = vec![0u16; (len as usize).div_ceil(2)];
                // SAFETY: `buf` has at least `len` bytes; `len` is updated by the call.
                let code = unsafe {
                    RegGetValueW(
                        self.0,
                        PCWSTR::null(),
                        &HSTRING::from(name),
                        RRF_RT_REG_SZ,
                        None,
                        Some(buf.as_mut_ptr().cast()),
                        Some(&mut len),
                    )
                };
                if code != ERROR_SUCCESS {
                    return None;
                }
                let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                Some(String::from_utf16_lossy(&buf[..n]))
            }
        }

        impl Drop for Key {
            fn drop(&mut self) {
                // SAFETY: the handle was opened by this wrapper and is closed exactly once.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }

        fn write_entry(e: &Entry) -> std::io::Result<()> {
            Key::create(&e.key)?.set(&e.name, &e.data)
        }

        fn notify_assoc_changed() {
            // SAFETY: SHCNE_ASSOCCHANGED takes no item pointers.
            unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
        }

        pub fn register(exe: &Path, names: &Names) -> std::io::Result<()> {
            if !exe.is_absolute() || !exe.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "the executable path must be an existing absolute file",
                ));
            }
            for e in entries(exe, names) {
                write_entry(&e)?;
            }
            let (name, data) = registered_app_value(names);
            Key::create(REGISTERED_APPS)?.set(&name, &data)?;
            notify_assoc_changed();
            tracing::info!(app = %names.app, "registered as a browser for the current user");
            Ok(())
        }

        fn delete_tree(path: &str) -> std::io::Result<()> {
            // SAFETY: deletes a subtree below HKCU; `path` is a valid string for the call.
            let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(path)) };
            if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND { Ok(()) } else { check(code) }
        }

        pub fn unregister(names: &Names) -> std::io::Result<()> {
            delete_tree(&names.prog_id_key())?;
            delete_tree(&names.client_key())?;
            if let Some(k) = Key::open(REGISTERED_APPS, KEY_WRITE) {
                // SAFETY: valid open key and value name.
                let code = unsafe { RegDeleteValueW(k.0, &HSTRING::from(names.app.as_str())) };
                if code != ERROR_SUCCESS && code != ERROR_FILE_NOT_FOUND {
                    check(code)?;
                }
            }
            notify_assoc_changed();
            Ok(())
        }

        pub fn any_key_exists(names: &Names) -> bool {
            Key::open(&names.prog_id_key(), KEY_READ).is_some()
                || Key::open(&names.client_key(), KEY_READ).is_some()
                || Key::open(REGISTERED_APPS, KEY_READ).is_some_and(|k| k.get(&names.app).is_some())
        }

        /// The ProgID Windows currently resolves for http, if any.
        fn current_http_handler() -> Option<String> {
            // SAFETY: initialises COM for this thread; a failure (already initialised with
            // another model) is fine. Balanced with CoUninitialize only when it succeeded.
            let inited = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let result = (|| {
                // SAFETY: standard in-proc COM activation of a system class.
                let reg: IApplicationAssociationRegistration =
                    unsafe { CoCreateInstance(&ApplicationAssociationRegistration, None, CLSCTX_INPROC_SERVER) }.ok()?;
                // SAFETY: valid interface; the returned string is CoTaskMem allocated.
                let p = unsafe { reg.QueryCurrentDefault(&HSTRING::from("http"), AT_URLPROTOCOL, AL_EFFECTIVE) }.ok()?;
                // SAFETY: `p` is a valid NUL-terminated string returned by the call.
                let s = unsafe { p.to_string() }.ok();
                // SAFETY: allocated by the shell with CoTaskMemAlloc, freed once.
                unsafe { CoTaskMemFree(Some(p.0.cast())) };
                s
            })();
            if inited {
                // SAFETY: balances the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
            result
        }

        pub fn registered_exe(names: &Names) -> Option<std::path::PathBuf> {
            Key::open(&format!(r"{}\shell\open\command", names.client_key()), KEY_READ)
                .and_then(|k| k.get(""))
                .and_then(|c| exe_of_command(&c))
                .map(std::path::PathBuf::from)
        }

        pub fn status(names: &Names) -> DefaultStatus {
            if current_http_handler().is_some_and(|h| h.eq_ignore_ascii_case(&names.prog_id)) {
                return DefaultStatus::Default;
            }
            let (name, _) = registered_app_value(names);
            let registered = Key::open(REGISTERED_APPS, KEY_READ).and_then(|k| k.get(&name)).is_some();
            let exe_ok = registered_exe(names).is_some_and(|p| p.is_file());
            if registered && exe_ok { DefaultStatus::Registered } else { DefaultStatus::NotRegistered }
        }

        pub fn open_default_apps_settings(names: &Names) -> bool {
            let uri = format!("ms-settings:defaultapps?registeredAppUser={}", names.app);
            // SAFETY: all strings are valid for the call; "open" verb on an ms-settings URI.
            let r = unsafe {
                ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(uri), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
            };
            // ShellExecute reports success with a value greater than 32.
            r.0 as usize > 32
        }
    }

    #[cfg(not(windows))]
    mod imp {
        use std::path::Path;

        use super::{DefaultStatus, Names};

        pub fn register(_exe: &Path, _names: &Names) -> std::io::Result<()> {
            Err(std::io::Error::other("default browser registration is Windows-only"))
        }
        pub fn unregister(_names: &Names) -> std::io::Result<()> {
            Ok(())
        }
        pub fn status(_names: &Names) -> DefaultStatus {
            DefaultStatus::NotRegistered
        }
        pub fn any_key_exists(_names: &Names) -> bool {
            false
        }
        pub fn registered_exe(_names: &Names) -> Option<std::path::PathBuf> {
            None
        }
        pub fn open_default_apps_settings(_names: &Names) -> bool {
            false
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn exe() -> std::path::PathBuf {
            std::path::PathBuf::from(r"C:\Program Files\Unlisted\Unlisted.exe")
        }

        #[test]
        fn suffix_validation() {
            assert_eq!(suffix_from(None), "");
            assert_eq!(suffix_from(Some("-Test")), "-Test");
            assert_eq!(suffix_from(Some("a b")), "");
            assert_eq!(suffix_from(Some(r"..\x")), "");
            assert_eq!(suffix_from(Some(&"x".repeat(33))), "");
        }

        #[test]
        fn names_follow_suffix() {
            let n = Names::new("-Test");
            assert_eq!(n.app, "VEIL-Test");
            assert_eq!(n.prog_id, "VEILHTML-Test");
            assert_eq!(n.capabilities_key(), r"Software\Clients\StartMenuInternet\VEIL-Test\Capabilities");
            let real = Names::new("");
            assert_eq!(real.prog_id_key(), r"Software\Classes\VEILHTML");
        }

        #[test]
        fn entries_are_complete_and_hkcu_relative() {
            let n = Names::new("-Test");
            let e = entries(&exe(), &n);
            assert!(e.iter().all(|x| x.key.starts_with(r"Software\")));
            let cmd = e.iter().find(|x| x.key.ends_with(r"VEILHTML-Test\shell\open\command")).unwrap();
            assert_eq!(cmd.data, r#""C:\Program Files\Unlisted\Unlisted.exe" --single-argument %1"#);
            let launch = e.iter().find(|x| x.key.ends_with(r"VEIL-Test\shell\open\command")).unwrap();
            assert_eq!(launch.data, r#""C:\Program Files\Unlisted\Unlisted.exe""#);
            for v in ["http", "https"] {
                assert!(e.iter().any(|x| x.key.ends_with("URLAssociations") && x.name == v && x.data == "VEILHTML-Test"));
            }
            for v in [".htm", ".html", ".pdf"] {
                assert!(e.iter().any(|x| x.key.ends_with("FileAssociations") && x.name == v && x.data == "VEILHTML-Test"));
            }
            assert!(e.iter().any(|x| x.name == "URL Protocol"));
            // What Windows shows says Unlisted (D-040); only the key names keep VEIL.
            assert!(e.iter().any(|x| x.name == "ApplicationName" && x.data == "Unlisted"));
            for shown in e.iter().filter(|x| matches!(x.name.as_str(), "FriendlyTypeName" | "ApplicationName" | "ApplicationDescription")) {
                assert!(shown.data.starts_with("Unlisted"), "{shown:?}");
            }
            // Nothing outside the app's own keys.
            assert!(e.iter().all(|x| x.key.contains("VEILHTML-Test") || x.key.contains("VEIL-Test")));
        }

        #[test]
        fn exe_of_command_parses() {
            assert_eq!(exe_of_command(r#""C:\a b\veil.exe" --x"#).as_deref(), Some(r"C:\a b\veil.exe"));
            assert_eq!(exe_of_command(r"C:\veil.exe %1").as_deref(), Some(r"C:\veil.exe"));
            assert_eq!(exe_of_command(""), None);
            assert_eq!(exe_of_command(r#""""#), None);
        }

        #[cfg(windows)]
        #[test]
        fn registry_round_trip_with_test_suffix() {
            // Distinct from the real keys and from other tests' keys.
            let n = Names::new(&format!("-UnitTest{}", std::process::id()));
            let exe = std::env::current_exe().unwrap();
            let _ = unregister_as(&n);
            assert!(!any_key_exists(&n));
            assert_eq!(status_as(&n), DefaultStatus::NotRegistered);
            register_as(&exe, &n).unwrap();
            register_as(&exe, &n).unwrap(); // idempotent
            assert!(any_key_exists(&n));
            assert_eq!(registered_exe(&n), Some(exe.clone()));
            assert_eq!(status_as(&n), DefaultStatus::Registered);
            unregister_as(&n).unwrap();
            unregister_as(&n).unwrap(); // idempotent
            assert!(!any_key_exists(&n), "test keys left behind");
            assert_eq!(status_as(&n), DefaultStatus::NotRegistered);
        }

        #[cfg(windows)]
        #[test]
        fn register_rejects_missing_exe() {
            let n = Names::new("-UnitTestMissing");
            assert!(register_as(std::path::Path::new(r"C:\definitely\not\here.exe"), &n).is_err());
            assert!(!any_key_exists(&n));
        }
    }
}
