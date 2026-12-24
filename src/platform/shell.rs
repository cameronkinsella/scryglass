//! Shell integration: reveal in file manager, properties dialog, file associations.

use std::path::Path;

// ---------------------------------------------------------------------------
// Open image location (reveal in file manager)
// ---------------------------------------------------------------------------

/// Open the file's parent folder in the native file manager and, on Windows,
/// select the file. Other platforms only open the folder.
pub fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "windows")]
    windows::reveal_in_file_manager(path);

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(parent) = path.parent() {
            let _ = open::that(parent);
        }
    }
}

// ---------------------------------------------------------------------------
// Image properties dialog
// ---------------------------------------------------------------------------

/// Open the native file properties dialog for the given path. A no-op off
/// Windows.
pub fn show_properties(path: &Path) {
    #[cfg(target_os = "windows")]
    windows::show_properties(path);

    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
    }
}

// ---------------------------------------------------------------------------
// File associations ("Default apps" registration)
// ---------------------------------------------------------------------------

/// Register this exe as an "Open with" candidate for every supported
/// format, per-user (no admin). Windows requires the user to pick the
/// default themselves in Settings, applications can only volunteer.
pub fn register_file_associations() -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    return windows::register_file_associations();

    #[cfg(not(target_os = "windows"))]
    anyhow::bail!("file association registration is Windows-only for now");
}

/// Remove everything `register_file_associations` wrote.
pub fn unregister_file_associations() -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    return windows::unregister_file_associations();

    #[cfg(not(target_os = "windows"))]
    anyhow::bail!("file association registration is Windows-only for now");
}

/// Whether this app is currently registered with the OS.
pub fn file_associations_registered() -> bool {
    #[cfg(target_os = "windows")]
    return windows::file_associations_registered();

    #[cfg(not(target_os = "windows"))]
    false
}

/// The registered ProgID groups: (progid, friendly name, extensions).
/// Extensions come from the live decoder registry, so new formats flow
/// through automatically. Plain archives (zip, 7z, rar) are left out; only
/// the comic variants are registered.
// Lives outside the windows module so the partition logic is tested on
// every platform.
#[cfg(any(target_os = "windows", test))]
pub fn association_groups() -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    let images: Vec<&'static str> = crate::media::registry::global().extensions().collect();
    let videos: Vec<&'static str> = crate::video::EXTENSIONS.to_vec();
    let mut comics = vec!["cbz", "cb7"];
    if cfg!(feature = "rar") {
        comics.push("cbr");
    }

    let mut groups = vec![("scryglass.image", "Image", images)];
    if !videos.is_empty() {
        groups.push(("scryglass.video", "Video", videos));
    }
    groups.push(("scryglass.comic", "Comic book archive", comics));
    groups
}

/// The per-user key listing a file type's "Open with" apps, paired with the
/// ProgID to add to it, for every supported format. The ProgID is the name of
/// an empty value, and the key is shared with every other app that opens the
/// type.
/// <https://learn.microsoft.com/en-us/windows/win32/shell/how-to-include-an-application-on-the-open-with-dialog-box>
#[cfg(any(target_os = "windows", test))]
fn open_with_entries() -> Vec<(String, &'static str)> {
    association_groups()
        .into_iter()
        .flat_map(|(progid, _, extensions)| {
            extensions.into_iter().map(move |ext| {
                let key = format!(r"Software\Classes\.{ext}\OpenWithProgids");
                (key, progid)
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_format_gets_an_open_with_entry() {
        let entries = open_with_entries();
        let has = |key: &str, progid| entries.iter().any(|(k, p)| k == key && *p == progid);
        assert!(has(
            r"Software\Classes\.png\OpenWithProgids",
            "scryglass.image"
        ));
        assert!(has(
            r"Software\Classes\.cbz\OpenWithProgids",
            "scryglass.comic"
        ));
        let supported: usize = association_groups().iter().map(|(_, _, e)| e.len()).sum();
        assert_eq!(entries.len(), supported);
    }

    #[test]
    fn association_groups_cover_core_formats() {
        let groups = association_groups();
        let find = |ext: &str| {
            groups
                .iter()
                .find(|(_, _, exts)| exts.contains(&ext))
                .map(|(progid, _, _)| *progid)
        };

        assert_eq!(find("png"), Some("scryglass.image"));
        assert_eq!(find("cbz"), Some("scryglass.comic"));
        // Plain archives stay unclaimed on purpose.
        assert_eq!(find("zip"), None);
        assert_eq!(find("rar"), None);
        #[cfg(feature = "video")]
        assert_eq!(find("mp4"), Some("scryglass.video"));
    }

    #[test]
    fn no_extension_is_claimed_by_two_groups() {
        let mut seen = std::collections::HashSet::new();
        for (_, _, exts) in association_groups() {
            for ext in exts {
                assert!(seen.insert(ext), "{ext} is claimed by more than one ProgID");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Windows implementation
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
mod windows {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use anyhow::Context;
    use windows_sys::Win32::System::Com;
    use windows_sys::Win32::UI::Shell;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    /// HKCU paths owned by the registration. The ProgID keys are ours too.
    /// `REGISTERED_APPS` and the "Open with" keys are shared with other apps,
    /// so unregistration deletes only our own values there.
    const CAPABILITIES: &str = r"Software\scryglass\Capabilities";
    const APP_ROOT: &str = r"Software\scryglass";
    const REGISTERED_APPS: &str = r"Software\RegisteredApplications";

    pub fn register_file_associations() -> anyhow::Result<()> {
        let exe = std::env::current_exe().context("locating the running exe")?;
        let exe = exe.display();
        let open_command = format!("\"{exe}\" \"%1\"");
        let icon = format!("\"{exe}\",0");

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);

        for (progid, friendly, extensions) in super::association_groups() {
            let (key, _) = hkcu
                .create_subkey(format!(r"Software\Classes\{progid}"))
                .with_context(|| format!("creating ProgID {progid}"))?;
            key.set_value("", &format!("scryglass {friendly}"))?;
            key.set_value("FriendlyTypeName", &format!("scryglass {friendly}"))?;
            let (icon_key, _) = key.create_subkey("DefaultIcon")?;
            icon_key.set_value("", &icon)?;
            let (cmd, _) = key.create_subkey(r"shell\open\command")?;
            cmd.set_value("", &open_command)?;

            let (assoc, _) = hkcu.create_subkey(format!(r"{CAPABILITIES}\FileAssociations"))?;
            for ext in extensions {
                assoc.set_value(format!(".{ext}"), &progid)?;
            }
        }

        let (caps, _) = hkcu.create_subkey(CAPABILITIES)?;
        caps.set_value("ApplicationName", &"scryglass")?;
        caps.set_value(
            "ApplicationDescription",
            &"A lightweight, blazing-fast image viewer",
        )?;

        // The capabilities only offer the app as a default. The "Open with"
        // menu reads its own list for each file type.
        for (path, progid) in super::open_with_entries() {
            let (key, _) = hkcu
                .create_subkey(&path)
                .with_context(|| format!("opening {path}"))?;
            key.set_value(progid, &"")?;
        }

        let (registered, _) = hkcu.create_subkey(REGISTERED_APPS)?;
        registered.set_value("scryglass", &CAPABILITIES)?;

        notify_shell();
        Ok(())
    }

    /// True only when nothing is missing, so a registration made before a
    /// format or the "Open with" entries were added is offered again.
    pub fn file_associations_registered() -> bool {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let has_value = |path: &str, name: &str| {
            hkcu.open_subkey(path)
                .and_then(|key| key.get_raw_value(name))
                .is_ok()
        };
        has_value(REGISTERED_APPS, "scryglass")
            && super::open_with_entries()
                .iter()
                .all(|(path, progid)| has_value(path, progid))
    }

    /// The uninstaller repeats this in `packaging/windows/scryglass.iss`, so
    /// anything added here belongs there too.
    pub fn unregister_file_associations() -> anyhow::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);

        if let Ok(registered) =
            hkcu.open_subkey_with_flags(REGISTERED_APPS, winreg::enums::KEY_SET_VALUE)
        {
            let _ = registered.delete_value("scryglass");
        }
        for (path, progid) in super::open_with_entries() {
            if let Ok(key) = hkcu.open_subkey_with_flags(&path, winreg::enums::KEY_SET_VALUE) {
                let _ = key.delete_value(progid);
            }
        }
        let _ = hkcu.delete_subkey_all(APP_ROOT);
        for (progid, _, _) in super::association_groups() {
            let _ = hkcu.delete_subkey_all(format!(r"Software\Classes\{progid}"));
        }

        notify_shell();
        Ok(())
    }

    /// A null-terminated UTF-16 copy of `s`, as the wide-string Win32 APIs
    /// expect.
    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Initializes COM for this thread and uninitializes it on drop, but only
    /// when this guard was the one that initialized it.
    struct ComGuard {
        owns: bool,
    }

    impl ComGuard {
        fn apartment_threaded() -> Self {
            // SAFETY: CoInitializeEx is always safe to call with a null
            // reserved pointer. A success code (>= 0) means the call took a
            // reference that drop must release. S_FALSE (already initialized
            // on this thread) still counts and is balanced too.
            let hr = unsafe {
                Com::CoInitializeEx(std::ptr::null(), Com::COINIT_APARTMENTTHREADED as u32)
            };
            Self { owns: hr >= 0 }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.owns {
                // SAFETY: balanced against this guard's successful
                // CoInitializeEx on the same thread.
                unsafe { Com::CoUninitialize() };
            }
        }
    }

    /// Owns a shell ITEMIDLIST and frees it with CoTaskMemFree on drop.
    struct Pidl(*mut Shell::Common::ITEMIDLIST);

    impl Drop for Pidl {
        fn drop(&mut self) {
            // SAFETY: the pointer came from SHParseDisplayName and is freed
            // exactly once, here.
            unsafe { Com::CoTaskMemFree(self.0 as *const _) };
        }
    }

    /// Tell Explorer the association set changed so menus refresh
    /// without a logoff.
    fn notify_shell() {
        const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
        // SAFETY: SHChangeNotify takes scalars and null item pointers, so
        // there is nothing to keep alive across the call.
        unsafe {
            Shell::SHChangeNotify(SHCNE_ASSOCCHANGED, 0, std::ptr::null(), std::ptr::null());
        }
    }

    /// Reveal a file in Explorer, reusing an existing window if possible.
    /// Uses `SHOpenFolderAndSelectItems`, which highlights the file.
    pub fn reveal_in_file_manager(path: &Path) {
        // The shell call needs COM up for its duration.
        let _com = ComGuard::apartment_threaded();

        let wide = to_wide(path.as_os_str());
        let mut pidl: *mut Shell::Common::ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: `wide` is a null-terminated UTF-16 string that lives past
        // the call; on success (hr == 0) SHParseDisplayName writes an owned
        // PIDL into `pidl`, which the Pidl guard then frees.
        let hr = unsafe {
            Shell::SHParseDisplayName(
                wide.as_ptr(),
                std::ptr::null_mut(),
                &mut pidl,
                0,
                std::ptr::null_mut(),
            )
        };
        if hr != 0 || pidl.is_null() {
            return;
        }
        let pidl = Pidl(pidl);
        // SAFETY: `pidl.0` is the valid PIDL just parsed; passing zero items
        // opens or reuses the folder window and selects the parsed item.
        unsafe {
            Shell::SHOpenFolderAndSelectItems(pidl.0, 0, std::ptr::null(), 0);
        }
    }

    /// Open the Windows Properties dialog via `ShellExecuteExW` with the
    /// `"properties"` verb and `SEE_MASK_INVOKEIDLIST`.
    pub fn show_properties(path: &Path) {
        const SEE_MASK_INVOKEIDLIST: u32 = 0x0000_000C;

        let verb: Vec<u16> = "properties\0".encode_utf16().collect();
        let file = to_wide(path.as_os_str());

        let mut info = Shell::SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<Shell::SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST,
            hwnd: std::ptr::null_mut(),
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpParameters: std::ptr::null(),
            lpDirectory: std::ptr::null(),
            nShow: 0, // SW_HIDE, the dialog manages its own window
            hInstApp: std::ptr::null_mut(),
            lpIDList: std::ptr::null_mut(),
            lpClass: std::ptr::null(),
            hkeyClass: std::ptr::null_mut(),
            dwHotKey: 0,
            // SAFETY: the anonymous union is a handle field unused by the
            // "properties" verb; zeroed is the documented "none" value.
            Anonymous: unsafe { std::mem::zeroed() },
            hProcess: std::ptr::null_mut(),
        };

        // SAFETY: `info` is fully initialized with cbSize set, and `verb` and
        // `file` are null-terminated strings that outlive the call.
        unsafe {
            Shell::ShellExecuteExW(&mut info);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn to_wide_appends_a_null_terminator() {
            assert_eq!(to_wide(OsStr::new("ab")), vec![0x61, 0x62, 0x00]);
        }

        #[test]
        fn to_wide_of_empty_is_just_the_terminator() {
            assert_eq!(to_wide(OsStr::new("")), vec![0x00]);
        }
    }
}
