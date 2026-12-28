//! Reads one folder for the panel, off the UI thread.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::DirEntry;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use iced::Task;
use iced::task::Handle;
use tokio::sync::Semaphore;

use super::{Message, places};
use crate::media::archive;
use crate::nav::{name_key, name_key_cmp};

/// A subfolder or an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: OsString,
    pub is_archive: bool,
    /// What the filter searches.
    lowercase: String,
}

impl Entry {
    pub(super) fn new(name: OsString, is_archive: bool) -> Self {
        Self {
            lowercase: name.to_string_lossy().to_lowercase(),
            name,
            is_archive,
        }
    }

    /// Whether the name has every one of these lowercase `words`.
    pub(super) fn matches(&self, words: &[&str]) -> bool {
        words.iter().all(|word| self.lowercase.contains(word))
    }
}

/// What a panel lists besides the folders and archives anyone would see.
#[derive(Debug, Clone)]
pub(super) struct Scope {
    pub show_hidden: bool,
    /// The server the open folder is on. It is listed even if Windows doesn't
    /// report it.
    #[cfg(windows)]
    pub server: Option<PathBuf>,
}

/// Whose turn it is to read from the drive or server that holds `dir`. One that
/// hangs holds up only itself, and picking it again waits for the first read
/// instead of taking up another thread.
///
/// Any folder can be a network mount on other systems, so there each folder has
/// its own.
pub(super) fn turn(dir: &Path) -> Arc<Semaphore> {
    static TURNS: LazyLock<Mutex<HashMap<OsString, Weak<Semaphore>>>> =
        LazyLock::new(Mutex::default);

    let place = if cfg!(windows) {
        let levels = places::ancestors(dir).take_while(|level| !places::is_drives(level));
        let place = levels.last().unwrap_or_default();
        place.as_os_str().to_ascii_lowercase()
    } else {
        dir.into()
    };
    let mut turns = TURNS.lock().unwrap();
    turns.retain(|_, turn| turn.strong_count() > 0);
    if let Some(turn) = turns.get(&place).and_then(Weak::upgrade) {
        return turn;
    }
    let turn = Arc::new(Semaphore::new(1));
    turns.insert(place, Arc::downgrade(&turn));
    turn
}

/// Read `dir` with `list` once the read holding `turn` is over. Dropping the
/// handle discards the result, and tells `list` through its second argument
/// that nobody wants it anymore.
pub(super) fn read(
    dir: PathBuf,
    turn: Arc<Semaphore>,
    list: impl FnOnce(&Path, &dyn Fn() -> bool) -> io::Result<Vec<Entry>> + Send + 'static,
) -> (Task<Message>, Handle) {
    let wait = async move {
        let turn = turn.acquire_owned().await.map_err(|e| e.to_string());
        let wanted = Arc::new(());
        let alive = Arc::downgrade(&wanted);
        let folder = dir.clone();
        let result = match turn {
            Ok(turn) => tokio::task::spawn_blocking(move || {
                let _turn = turn;
                list(&folder, &|| alive.strong_count() > 0)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|entries| entries.map(Arc::from).map_err(|e| e.to_string())),
            Err(e) => Err(e),
        };
        drop(wanted);
        Message::Listed(dir, result)
    };
    let (task, handle) = Task::perform(wait, |message| message).abortable();
    (task, handle.abort_on_drop())
}

/// What is in `dir`, which can also be a server or the list of drives.
pub(super) fn list(dir: &Path, scope: &Scope, wanted: &dyn Fn() -> bool) -> io::Result<Vec<Entry>> {
    #[cfg(windows)]
    {
        use crate::platform::network;

        if places::is_drives(dir) {
            // Without a network there are still drives.
            let connections = network::connections().unwrap_or_default();
            let open = scope.server.as_deref();
            return Ok(drive_entries(network::drive_letters(), &connections, open));
        }
        if let Some(server) = places::server(dir) {
            let shares = network::disk_shares(server)?;
            return Ok(share_entries(shares, scope.show_hidden));
        }
    }
    list_folder(dir, scope.show_hidden, wanted)
}

/// The drives whose bit is set in `letters`, and then the servers of
/// `connections` and of the `open` folder. Goes by the names alone, since a drive or server
/// that is asleep would take long to answer.
#[cfg(windows)]
fn drive_entries(letters: u32, connections: &[String], open: Option<&Path>) -> Vec<Entry> {
    let used = ('A'..='Z').enumerate();
    let used = used.filter(|(bit, _)| letters & (1 << bit) != 0);
    let drives = used.map(|(_, letter)| Entry::new(format!("{letter}:\\").into(), false));
    let mut servers: Vec<Entry> = Vec::new();
    let connected = connections.iter().map(Path::new).chain(open);
    for server in connected.filter_map(places::server_of) {
        if !servers.iter().any(|s| super::same_path(&s.name, &server)) {
            servers.push(Entry::new(server.into(), false));
        }
    }
    drives.chain(in_order(servers)).collect()
}

/// A share is hidden when its name ends with `$`, like the administrative `C$`.
#[cfg(windows)]
fn share_entries(shares: Vec<String>, show_hidden: bool) -> Vec<Entry> {
    let shares = shares.into_iter();
    let shown = shares.filter(|name| show_hidden || !name.ends_with('$'));
    in_order(shown.map(|name| Entry::new(name.into(), false)).collect())
}

/// The subfolders of `dir` and then its archives.
fn list_folder(dir: &Path, show_hidden: bool, wanted: &dyn Fn() -> bool) -> io::Result<Vec<Entry>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        if !wanted() {
            return Ok(Vec::new());
        }
        let entry = entry?;
        if !show_hidden && is_hidden(&entry) {
            continue;
        }
        let Ok(mut kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            let Ok(target) = std::fs::metadata(entry.path()) else {
                continue;
            };
            kind = target.file_type();
        }
        let name = entry.file_name();
        let is_archive = kind.is_file() && archive::is_archive(Path::new(&name));
        if kind.is_dir() || is_archive {
            found.push(Entry::new(name, is_archive));
        }
    }
    Ok(in_order(found))
}

/// Folders and then archives, each in the order of the platform's file manager.
fn in_order(entries: Vec<Entry>) -> Vec<Entry> {
    let entries = entries.into_iter();
    let mut keyed: Vec<_> = entries.map(|e| (name_key(&e.name), e)).collect();
    keyed.sort_by(|(a_key, a), (b_key, b)| {
        let archives_last = a.is_archive.cmp(&b.is_archive);
        archives_last.then_with(|| name_key_cmp(a_key, b_key))
    });
    keyed.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(windows)]
fn is_hidden(entry: &DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

    // The attributes came with the listing, so this doesn't touch the disk.
    let metadata = entry.metadata();
    metadata.is_ok_and(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
}

#[cfg(not(windows))]
fn is_hidden(entry: &DirEntry) -> bool {
    entry.file_name().as_encoded_bytes().starts_with(b".")
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use iced::futures::StreamExt;

    use super::*;

    fn names(entries: &[Entry]) -> Vec<String> {
        let name = |e: &Entry| e.name.to_string_lossy().into_owned();
        entries.iter().map(name).collect()
    }

    async fn result(task: Task<Message>) -> Option<Message> {
        let mut stream = iced_runtime::task::into_stream(task)?;
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                return Some(message);
            }
        }
        None
    }

    #[test]
    fn lists_folders_then_archives_in_natural_order() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["Set 10", "Set 9", "archive.d"] {
            std::fs::create_dir(dir.path().join(folder)).unwrap();
        }
        for file in ["b 10.zip", "b 2.cbz", "photo.png", "notes.txt", "A.7z"] {
            std::fs::write(dir.path().join(file), []).unwrap();
        }
        let entries = list_folder(dir.path(), false, &|| true).unwrap();
        assert_eq!(
            names(&entries),
            [
                "archive.d",
                "Set 9",
                "Set 10",
                "A.7z",
                "b 2.cbz",
                "b 10.zip"
            ]
        );
        let archives: Vec<bool> = entries.iter().map(|e| e.is_archive).collect();
        assert_eq!(archives, [false, false, false, true, true, true]);
    }

    #[test]
    fn a_folder_named_like_an_archive_is_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("old.zip")).unwrap();
        let entries = list_folder(dir.path(), false, &|| true).unwrap();
        assert!(!entries[0].is_archive);
    }

    #[cfg(unix)]
    #[test]
    fn links_count_as_what_they_point_at() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let shown = dir.path().join("shown");
        std::fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
        std::fs::create_dir(&shown).unwrap();
        symlink(dir.path().join("elsewhere"), shown.join("linked")).unwrap();
        symlink(dir.path().join("gone"), shown.join("broken")).unwrap();
        assert_eq!(
            names(&list_folder(&shown, false, &|| true).unwrap()),
            ["linked"]
        );
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(list_folder(&dir.path().join("gone"), false, &|| true).is_err());
    }

    #[test]
    fn an_unwanted_listing_stops_at_the_next_entry() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..20 {
            std::fs::create_dir(dir.path().join(i.to_string())).unwrap();
        }
        let asked = AtomicUsize::new(0);
        let wanted = || asked.fetch_add(1, Ordering::Relaxed) < 3;
        assert!(list_folder(dir.path(), false, &wanted).unwrap().is_empty());
        assert_eq!(asked.into_inner(), 4);
    }

    #[test]
    fn hidden_entries_are_listed_only_on_request() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".dot.zip"), []).unwrap();
        std::fs::write(dir.path().join("shown.zip"), []).unwrap();
        #[cfg(windows)]
        for (name, attribute) in [("hidden.zip", 2), ("system.zip", 4)] {
            use std::os::windows::fs::OpenOptionsExt;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true).attributes(attribute);
            options.open(dir.path().join(name)).unwrap();
        }
        let listed = |show_hidden| {
            let mut names = names(&list_folder(dir.path(), show_hidden, &|| true).unwrap());
            names.sort();
            names
        };
        if cfg!(windows) {
            assert_eq!(listed(false), [".dot.zip", "shown.zip", "system.zip"]);
            let all = [".dot.zip", "hidden.zip", "shown.zip", "system.zip"];
            assert_eq!(listed(true), all);
        } else {
            assert_eq!(listed(false), ["shown.zip"]);
            assert_eq!(listed(true), [".dot.zip", "shown.zip"]);
        }
    }

    /// Most of these drives don't exist, which looking at them would show.
    #[cfg(windows)]
    #[test]
    fn drives_and_servers_are_listed_by_name_alone() {
        let all = drive_entries((1 << 26) - 1, &[], None);
        assert_eq!(all.len(), 26);
        assert_eq!(names(&all)[25], r"Z:\");

        let connected = [r"\\nas\IPC$", r"\\NAS\music", r"\\attic\x"].map(String::from);
        let open = |open: &str| names(&drive_entries(0b1100, &connected, Some(Path::new(open))));
        assert_eq!(open(r"\\Nas"), [r"C:\", r"D:\", r"\\attic", r"\\nas"]);
        let unreported = [r"C:\", r"D:\", r"\\attic", r"\\cellar", r"\\nas"];
        assert_eq!(open(r"\\cellar"), unreported);
    }

    #[cfg(windows)]
    #[test]
    fn administrative_shares_are_hidden() {
        let shares = ["photos", "C$", "art"].map(String::from).to_vec();
        assert_eq!(
            names(&share_entries(shares.clone(), false)),
            ["art", "photos"]
        );
        assert_eq!(share_entries(shares, true).len(), 3);
    }

    #[test]
    fn a_name_matches_when_it_has_every_word() {
        let entry = Entry::new("Night Ferry 04.CBZ".into(), true);
        assert!(entry.matches(&["ferry", "04"]));
        assert!(entry.matches(&["cbz"]));
        assert!(!entry.matches(&["ferry", "05"]));
        assert!(entry.matches(&[]));
    }

    #[tokio::test]
    async fn a_failed_read_carries_its_reason() {
        let turn = Arc::new(Semaphore::new(1));
        let (task, _read) = read("X:/pics".into(), turn, |_, _| {
            Err(io::Error::other("no such drive"))
        });
        let Some(Message::Listed(dir, Err(reason))) = result(task).await else {
            panic!("expected a failed listing");
        };
        assert_eq!(dir, Path::new("X:/pics"));
        assert_eq!(reason, "no such drive");
    }

    type List = dyn Fn(&Path, &dyn Fn() -> bool) -> io::Result<Vec<Entry>> + Send + Sync;

    /// Stands in for a drive that takes until `release` to answer.
    struct SlowDrive {
        started: mpsc::Receiver<PathBuf>,
        release: mpsc::Sender<()>,
        list: Arc<List>,
        cancelled: Arc<AtomicUsize>,
    }

    impl SlowDrive {
        fn new() -> Self {
            let (start, started) = mpsc::channel();
            let (release, released) = mpsc::channel();
            let (start, released) = (Mutex::new(start), Mutex::new(released));
            let cancelled = Arc::new(AtomicUsize::new(0));
            let count = cancelled.clone();
            Self {
                started,
                release,
                cancelled,
                list: Arc::new(move |dir, wanted| {
                    start.lock().unwrap().send(dir.to_path_buf()).unwrap();
                    released.lock().unwrap().recv().unwrap();
                    if !wanted() {
                        count.fetch_add(1, Ordering::SeqCst);
                    }
                    Ok(vec![Entry::new("found".into(), false)])
                }),
            }
        }

        fn read(&self, dir: &str, turn: &Arc<Semaphore>) -> (Task<Message>, Handle) {
            let list = self.list.clone();
            read(dir.into(), turn.clone(), move |dir, wanted| {
                list(dir, wanted)
            })
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_drive_reads_one_folder_at_a_time() {
        let drive = SlowDrive::new();
        let turn = Arc::new(Semaphore::new(1));
        let (first, _first_read) = drive.read("first", &turn);
        let (second, _second_read) = drive.read("second", &turn);
        let first = tokio::spawn(result(first));
        assert_eq!(drive.started.recv().unwrap(), Path::new("first"));
        let second = tokio::spawn(result(second));
        assert!(
            drive
                .started
                .recv_timeout(Duration::from_millis(100))
                .is_err()
        );
        drive.release.send(()).unwrap();
        assert!(first.await.unwrap().is_some());
        assert_eq!(drive.started.recv().unwrap(), Path::new("second"));
        drive.release.send(()).unwrap();
        assert!(second.await.unwrap().is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn leaving_a_slow_folder_drops_its_result_and_every_waiting_read() {
        let drive = SlowDrive::new();
        let turn = Arc::new(Semaphore::new(1));
        let (left, left_read) = drive.read("left", &turn);
        let (skipped, skipped_read) = drive.read("skipped", &turn);
        let (wanted, _wanted_read) = drive.read("wanted", &turn);
        let left = tokio::spawn(result(left));
        assert_eq!(drive.started.recv().unwrap(), Path::new("left"));
        let skipped = tokio::spawn(result(skipped));
        let wanted = tokio::spawn(result(wanted));

        // Both end at once, while the drive still hasn't answered.
        drop((left_read, skipped_read));
        assert!(left.await.unwrap().is_none());
        assert!(skipped.await.unwrap().is_none());

        drive.release.send(()).unwrap();
        assert_eq!(drive.started.recv().unwrap(), Path::new("wanted"));
        assert_eq!(drive.cancelled.load(Ordering::SeqCst), 1);
        drive.release.send(()).unwrap();
        assert!(wanted.await.unwrap().is_some());
    }

    #[test]
    fn each_place_has_its_own_turn() {
        let (place, same, others) = if cfg!(windows) {
            let others = [r"\\turns-2", r"C:\", r"D:\", ""];
            (r"\\turns\art\a", r"\\TURNS", others)
        } else {
            ("/mnt/a", "/mnt/a", ["/mnt/b", "/mnt", "/", "/home"])
        };
        let first = turn(Path::new(place));
        assert!(Arc::ptr_eq(&first, &turn(Path::new(same))));
        for other in others {
            assert!(!Arc::ptr_eq(&first, &turn(Path::new(other))), "{other}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hanging_server_holds_up_only_itself() {
        let server = SlowDrive::new();
        let pick = || {
            let dir = r"\\hanging";
            let (task, read) = server.read(dir, &turn(Path::new(dir)));
            (tokio::spawn(result(task)), read)
        };
        let (left, left_read) = pick();
        server.started.recv().unwrap();
        drop(left_read);
        assert!(left.await.unwrap().is_none());

        // Picked again, it waits without a second thread.
        let (again, _again_read) = pick();
        let wait = Duration::from_millis(100);
        assert!(server.started.recv_timeout(wait).is_err());

        let elsewhere = PathBuf::from(r"Q:\pics");
        let (other, _other_read) = read(elsewhere.clone(), turn(&elsewhere), |_, _| Ok(vec![]));
        assert!(result(other).await.is_some());

        for _ in 0..2 {
            server.release.send(()).unwrap();
        }
        assert!(again.await.unwrap().is_some());
    }
}
