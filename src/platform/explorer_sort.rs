//! Best-effort snapshot of an open Explorer folder's actual display order.
//! COM objects stay on the blocking worker and are released before CoUninitialize.

use std::ffi::OsString;
use std::path::PathBuf;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellItem, IShellItemArray, IShellWindows,
    SHCreateItemFromIDList, SID_STopLevelBrowser, SIGDN_FILESYSPATH, SIGDN_PARENTRELATIVEPARSING,
    SVGIO_ALLVIEW, SVGIO_FLAG_VIEWORDER, ShellWindows,
};
use windows::core::Interface;

/// A hung shell extension must not hold opening or manual sorting indefinitely.
/// The permit stays with the native call after timeout: at most one can linger.
pub async fn order(files: std::sync::Arc<Vec<PathBuf>>) -> Option<Vec<PathBuf>> {
    static GATE: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(1)));
    bounded_query(GATE.clone(), std::time::Duration::from_secs(2), move || {
        order_blocking(&files)
    })
    .await
}

async fn bounded_query(
    gate: std::sync::Arc<tokio::sync::Semaphore>,
    timeout: std::time::Duration,
    query: impl FnOnce() -> Option<Vec<PathBuf>> + Send + 'static,
) -> Option<Vec<PathBuf>> {
    tokio::time::timeout(timeout, async move {
        let permit = gate.acquire_owned().await.ok()?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            query()
        })
        .await
        .ok()
        .flatten()
    })
    .await
    .ok()
    .flatten()
}

/// Read the first matching Explorer view that contains every requested file.
fn order_blocking(files: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let dir = std::fs::canonicalize(files.first()?.parent()?).ok()?;
    // SAFETY: initialize this worker's apartment; all interfaces below are local
    // and drop before the apartment guard. Failure leaves manual sorting active.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: the guard exists only after successful initialization
                // on this thread and outlives every COM interface created here.
                unsafe { CoUninitialize() };
            }
        }
        let _apartment = Apartment;
        let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        for index in 0..shell.Count().ok()? {
            let candidate = (|| {
                let dispatch = shell.Item(&VARIANT::from(index)).ok()?;
                let provider: IServiceProvider = dispatch.cast().ok()?;
                let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser).ok()?;
                let view: IFolderView = browser.QueryActiveShellView().ok()?.cast().ok()?;
                let persisted: IPersistFolder2 = view.GetFolder().ok()?;
                let pidl = persisted.GetCurFolder().ok()?;
                let folder = SHCreateItemFromIDList::<IShellItem>(pidl);
                CoTaskMemFree(Some(pidl.cast()));
                let folder = folder.ok()?;
                if std::fs::canonicalize(item_name(&folder, SIGDN_FILESYSPATH)?).ok()? != dir {
                    return None;
                }
                let items: IShellItemArray =
                    view.Items(SVGIO_ALLVIEW | SVGIO_FLAG_VIEWORDER).ok()?;
                // Match during enumeration; do not build a second full path list.
                match_order(
                    files,
                    (0..items.GetCount().ok()?)
                        .map(|i| item_name(&items.GetItemAt(i).ok()?, SIGDN_PARENTRELATIVEPARSING)),
                )
            })();
            if candidate.is_some() {
                return candidate;
            }
        }
    }
    None
}

unsafe fn item_name(item: &IShellItem, kind: windows::Win32::UI::Shell::SIGDN) -> Option<OsString> {
    use std::os::windows::ffi::OsStringExt;
    // SAFETY: the caller keeps the COM apartment and item alive. The returned
    // NUL-terminated UTF-16 string is copied before freeing its COM allocation.
    unsafe {
        let value = item.GetDisplayName(kind).ok()?;
        let path = OsString::from_wide(value.as_wide());
        CoTaskMemFree(Some(value.0.cast()));
        Some(path)
    }
}

fn match_order(
    files: &[PathBuf],
    names: impl IntoIterator<Item = Option<OsString>>,
) -> Option<Vec<PathBuf>> {
    // The parent folder was already verified. Match exact entry names, preserving
    // case-sensitive folders and symlinks without any per-file filesystem calls.
    let mut remaining = files
        .iter()
        .map(|p| Some((p.file_name()?, p)))
        .collect::<Option<std::collections::HashMap<_, _>>>()?;
    if remaining.len() != files.len() {
        return None;
    }
    let mut result = Vec::with_capacity(files.len());
    for name in names {
        let name = name?;
        if let Some(original) = remaining.remove(name.as_os_str()) {
            result.push(original.clone());
            if remaining.is_empty() {
                break;
            }
        }
    }
    // A filtered/stale Explorer view must never hide files from the viewer.
    remaining.is_empty().then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn timed_out_native_call_keeps_its_slot_and_queued_calls_do_not_start() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        use std::time::Duration;
        let gate = Arc::new(tokio::sync::Semaphore::new(1));
        let (release, blocked) = std::sync::mpsc::channel();
        let (started, running) = tokio::sync::oneshot::channel();
        let first = tokio::spawn(bounded_query(
            gate.clone(),
            Duration::from_millis(200),
            move || {
                let _ = started.send(());
                let _ = blocked.recv_timeout(Duration::from_secs(5));
                None
            },
        ));
        running.await.unwrap();
        assert!(first.await.unwrap().is_none());
        assert_eq!(gate.available_permits(), 0);
        let called = Arc::new(AtomicBool::new(false));
        let flag = called.clone();
        assert!(
            bounded_query(gate.clone(), Duration::from_millis(20), move || {
                flag.store(true, Ordering::Relaxed);
                None
            })
            .await
            .is_none()
        );
        assert!(!called.load(Ordering::Relaxed));
        release.send(()).unwrap();
        let permit = tokio::time::timeout(Duration::from_secs(2), gate.acquire())
            .await
            .unwrap()
            .unwrap();
        drop(permit);
    }

    #[test]
    fn matching_stops_after_the_last_required_media_file() {
        let files = vec![PathBuf::from("a.png")];
        let names =
            std::iter::once(Some(OsString::from("a.png"))).chain(std::iter::from_fn(|| {
                panic!("unneeded Explorer entry was requested")
            }));
        assert_eq!(match_order(&files, names), Some(files));
    }

    #[test]
    fn large_order_matches_without_touching_individual_files() {
        // These paths need not exist: matching is entirely in memory after
        // Explorer's parent folder has been checked.
        let files: Vec<_> = (0..10_000)
            .map(|i| PathBuf::from(format!("absent/{i}.png")))
            .collect();
        let names = (0..10_000)
            .rev()
            .map(|i| Some(OsString::from(format!("{i}.png"))));
        let ordered = match_order(&files, names).unwrap();
        assert!(ordered.iter().eq(files.iter().rev()));
    }

    #[test]
    fn matching_preserves_case_distinctions() {
        let files = vec![PathBuf::from("a.png"), PathBuf::from("A.png")];
        assert_eq!(
            match_order(&files, [Some("A.png".into()), Some("a.png".into())]),
            Some(vec![files[1].clone(), files[0].clone()])
        );
    }

    #[test]
    fn preserves_explorer_order_without_losing_files() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<_> = ["a.png", "b.png", "c.txt"]
            .map(|n| dir.path().join(n))
            .into();
        for file in &files {
            std::fs::write(file, []).unwrap();
        }
        assert_eq!(
            match_order(
                &files[..2],
                [
                    Some("b.png".into()),
                    Some("c.txt".into()),
                    Some("a.png".into())
                ]
            ),
            Some(vec![files[1].clone(), files[0].clone()])
        );
        assert_eq!(
            match_order(&files, [Some("a.png".into()), Some("b.png".into())]),
            None
        );
    }
}
