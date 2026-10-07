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

/// Capture before opening the viewer can take focus from the source window.
pub fn foreground_window() -> Option<isize> {
    // SAFETY: this only reads the current foreground handle; no window is changed.
    let handle = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    (!handle.is_null()).then_some(handle as isize)
}

/// A hung shell extension must not hold opening or manual sorting indefinitely.
/// The permit stays with the native call after timeout: at most one can linger.
///
/// `retry` asks a second time before giving up, for a list that already follows
/// Explorer: a file just added or renamed can reach us before Explorer shows it.
pub async fn order(
    files: std::sync::Arc<Vec<PathBuf>>,
    preferred: Option<isize>,
    retry: bool,
) -> Option<Vec<PathBuf>> {
    /// A guess at how far Explorer lags, short enough not to feel stuck when
    /// its window was simply closed.
    const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(500);
    static GATE: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(1)));
    query_with_retry(retry.then_some(RETRY_DELAY), || {
        let files = files.clone();
        bounded_query(GATE.clone(), std::time::Duration::from_secs(2), move || {
            order_blocking(&files, preferred)
        })
    })
    .await
}

/// Run `query`, and once more after the `retry` delay if it found nothing.
async fn query_with_retry<F: Future<Output = Option<Vec<PathBuf>>>>(
    retry: Option<std::time::Duration>,
    mut query: impl FnMut() -> F,
) -> Option<Vec<PathBuf>> {
    let found = query().await;
    let Some(delay) = retry.filter(|_| found.is_none()) else {
        return found;
    };
    tokio::time::sleep(delay).await;
    query().await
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

/// Prefer the source window, then the first complete matching view.
fn order_blocking(files: &[PathBuf], preferred: Option<isize>) -> Option<Vec<PathBuf>> {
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
        let browsers = (0..shell.Count().ok()?).filter_map(|index| {
            let dispatch = shell.Item(&VARIANT::from(index)).ok()?;
            let provider: IServiceProvider = dispatch.cast().ok()?;
            provider
                .QueryService::<IShellBrowser>(&SID_STopLevelBrowser)
                .ok()
        });
        first_usable(
            browsers,
            preferred.map(|handle| {
                move |browser: &IShellBrowser| {
                    browser.GetWindow().is_ok_and(|window| {
                        // The browser can expose a child of the foreground frame.
                        use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor};
                        GetAncestor(window.0, GA_ROOT) as isize == handle
                    })
                }
            }),
            |browser| {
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
            },
        )
    }
}

/// Try every view of the source window before any other, since each Windows 11
/// tab is a view of its own. Each candidate is read at most once, and an
/// unavailable source preserves the original fallback order.
fn first_usable<T, R>(
    candidates: impl IntoIterator<Item = T>,
    preferred: Option<impl FnMut(&T) -> bool>,
    mut query: impl FnMut(T) -> Option<R>,
) -> Option<R> {
    let Some(mut preferred) = preferred else {
        return candidates.into_iter().find_map(query);
    };
    let mut fallbacks = Vec::new();
    for candidate in candidates {
        if !preferred(&candidate) {
            fallbacks.push(candidate);
        } else if let Some(found) = query(candidate) {
            return Some(found);
        }
    }
    fallbacks.into_iter().find_map(query)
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

    #[test]
    fn preferred_view_wins_without_reading_fallbacks_or_later_views() {
        let candidates = [1, 2].into_iter().chain(std::iter::once_with(|| {
            panic!("enumerated beyond usable source")
        }));
        assert_eq!(
            first_usable(candidates, Some(|v: &i32| *v == 2), |v| {
                assert_eq!(v, 2);
                Some(v)
            }),
            Some(2)
        );
    }

    #[test]
    fn unusable_or_missing_source_keeps_first_usable_fallback() {
        for source in [Some(3), Some(9), None] {
            let mut queried = Vec::new();
            let result = first_usable([1, 2, 3, 4], source.map(|s| move |v: &i32| *v == s), |v| {
                queried.push(v);
                (v == 2 || v == 4).then_some(v)
            });
            assert_eq!(result, Some(2));
            assert_eq!(
                queried,
                if source == Some(3) {
                    vec![3, 1, 2]
                } else {
                    vec![1, 2]
                }
            );
        }
    }

    #[test]
    fn every_tab_of_the_source_window_is_tried_before_another_window() {
        // Windows 11 lists each tab as its own view under one window.
        let views = [("other", true), ("source", false), ("source", true)];
        assert_eq!(
            first_usable(views, Some(|v: &(&str, bool)| v.0 == "source"), |v| {
                v.1.then_some(v.0)
            }),
            Some("source")
        );
    }

    #[tokio::test]
    async fn only_a_failed_query_with_a_retry_is_repeated_and_only_once() {
        let delay = Some(std::time::Duration::from_millis(1));
        for (retry, usable_on, expected_calls, found) in [
            (delay, 1, 1, true),
            (delay, 2, 2, true),
            (delay, 3, 2, false),
            (None, 2, 1, false),
        ] {
            let calls = std::cell::Cell::new(0);
            let result = query_with_retry(retry, || {
                calls.set(calls.get() + 1);
                std::future::ready((calls.get() >= usable_on).then(Vec::new))
            })
            .await;
            assert_eq!((calls.get(), result.is_some()), (expected_calls, found));
        }
    }

    #[test]
    fn no_preference_stops_at_first_usable_view() {
        let candidates = std::iter::once(1).chain(std::iter::once_with(|| panic!("unneeded view")));
        assert_eq!(
            first_usable(candidates, None::<fn(&i32) -> bool>, Some),
            Some(1)
        );
        assert_eq!(
            first_usable([1, 2], Some(|_: &i32| false), |_| None::<i32>),
            None
        );
    }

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
