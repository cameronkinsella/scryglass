//! Reads one folder for the panel, off the UI thread.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::DirEntry;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use iced::Task;
use iced::task::Handle;
use tokio::sync::Semaphore;

use super::{Message, places};
use crate::config::AppConfig;
use crate::media::archive;
use crate::nav::{name_key, name_key_cmp};
use crate::paths::same_path;

/// What a read found.
#[derive(Debug, Default)]
pub struct Contents {
    pub entries: Vec<Entry>,
    /// Opening the folder would show something, hidden files included.
    pub has_media: bool,
}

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
    /// The folder or archive the panel started from. What leads down to it is
    /// listed even if it is hidden, or a server that Windows doesn't report.
    pub start: PathBuf,
}

impl Scope {
    /// Whether to list the hidden entries of `dir` with this name.
    fn shows_hidden(&self, dir: &Path) -> impl Fn(&OsStr) -> bool + use<> {
        let to_start = places::entry_towards(dir, &self.start);
        let show_hidden = self.show_hidden;
        move |name| {
            show_hidden
                || to_start
                    .as_ref()
                    .is_some_and(|entry| same_path(entry, name))
        }
    }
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
    list: impl FnOnce(&Path, &dyn Fn() -> bool) -> io::Result<Contents> + Send + 'static,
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
            .and_then(|contents| contents.map(Arc::new).map_err(|e| e.to_string())),
            Err(e) => Err(e),
        };
        drop(wanted);
        Message::Listed(dir, result)
    };
    let (task, handle) = Task::perform(wait, |message| message).abortable();
    (task, handle.abort_on_drop())
}

/// What is in `dir`, which can also be a server or the list of drives.
pub(super) fn list(dir: &Path, scope: &Scope, wanted: &dyn Fn() -> bool) -> io::Result<Contents> {
    #[cfg(windows)]
    {
        use crate::platform::network;

        let without_media = |entries| Contents {
            entries,
            has_media: false,
        };
        if places::is_drives(dir) {
            // Without a network there are still drives.
            let connections = network::connections().unwrap_or_default();
            let letters = network::drive_letters();
            return Ok(without_media(drive_entries(
                letters,
                &connections,
                &scope.start,
            )));
        }
        if let Some(server) = places::server(dir) {
            let shares = network::disk_shares(server)?;
            return Ok(without_media(share_entries(
                shares,
                scope.shows_hidden(dir),
            )));
        }
    }
    list_folder(dir, scope, wanted)
}

/// The drives whose bit is set in `letters`, and then the servers of
/// `connections` and of the panel's `start`. Goes by the names alone, since a
/// drive or server that is asleep would take long to answer.
#[cfg(windows)]
fn drive_entries(letters: u32, connections: &[String], start: &Path) -> Vec<Entry> {
    let used = ('A'..='Z').enumerate();
    let used = used.filter(|(bit, _)| letters & (1 << bit) != 0);
    let drives = used.map(|(_, letter)| Entry::new(format!("{letter}:\\").into(), false));
    let mut servers: Vec<Entry> = Vec::new();
    let connected = connections.iter().map(Path::new).chain([start]);
    for server in connected.filter_map(places::server_of) {
        if !servers.iter().any(|s| same_path(&s.name, &server)) {
            servers.push(Entry::new(server.into(), false));
        }
    }
    drives.chain(in_order(servers)).collect()
}

/// A share is hidden when its name ends with `$`, like the administrative `C$`.
#[cfg(windows)]
fn share_entries(shares: Vec<String>, shows_hidden: impl Fn(&OsStr) -> bool) -> Vec<Entry> {
    let shares = shares.into_iter();
    let shown = shares.filter(|name| !name.ends_with('$') || shows_hidden(name.as_ref()));
    in_order(shown.map(|name| Entry::new(name.into(), false)).collect())
}

/// The subfolders of `dir` and then its archives.
fn list_folder(dir: &Path, scope: &Scope, wanted: &dyn Fn() -> bool) -> io::Result<Contents> {
    let shows_hidden = scope.shows_hidden(dir);
    let mut found = Vec::new();
    let mut has_media = false;
    for entry in std::fs::read_dir(dir)? {
        if !wanted() {
            return Ok(Contents::default());
        }
        let entry = entry?;
        let name = entry.file_name();
        has_media |= AppConfig::is_supported(Path::new(&name));
        if is_hidden(&entry) && !shows_hidden(&name) {
            continue;
        }
        let Ok(is_folder) = is_folder(&entry) else {
            continue;
        };
        let is_archive = !is_folder && archive::is_archive(Path::new(&name));
        if is_folder || is_archive {
            found.push(Entry::new(name, is_archive));
        }
    }
    let entries = in_order(found);
    Ok(Contents { entries, has_media })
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

/// Whether `entry` is a folder or a link to one.
#[cfg(windows)]
fn is_folder(entry: &DirEntry) -> io::Result<bool> {
    use std::os::windows::fs::FileTypeExt;

    // The listing says what a link leads to. Looking there could take as long as
    // a server that is asleep.
    let kind = entry.file_type()?;
    Ok(kind.is_dir() || kind.is_symlink_dir())
}

#[cfg(not(windows))]
fn is_folder(entry: &DirEntry) -> io::Result<bool> {
    let kind = entry.file_type()?;
    if kind.is_symlink() {
        return Ok(std::fs::metadata(entry.path())?.is_dir());
    }
    Ok(kind.is_dir())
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

    fn only_shown() -> Scope {
        Scope {
            show_hidden: false,
            start: PathBuf::new(),
        }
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
        let entries = list_folder(dir.path(), &only_shown(), &|| true)
            .unwrap()
            .entries;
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
        let entries = list_folder(dir.path(), &only_shown(), &|| true)
            .unwrap()
            .entries;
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
            names(
                &list_folder(&shown, &only_shown(), &|| true)
                    .unwrap()
                    .entries
            ),
            ["linked"]
        );
    }

    /// Looking at the target of a link can take as long as its server does.
    #[cfg(windows)]
    #[test]
    fn a_link_is_listed_without_looking_at_its_target() {
        let dir = tempfile::tempdir().unwrap();
        // A junction, since making other links needs permission.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([dir.path().join("linked"), dir.path().join("gone")])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let entries = list_folder(dir.path(), &only_shown(), &|| true)
            .unwrap()
            .entries;
        assert_eq!(names(&entries), ["linked"]);
        assert!(!entries[0].is_archive);
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(list_folder(&dir.path().join("gone"), &only_shown(), &|| true).is_err());
    }

    #[test]
    fn an_unwanted_listing_stops_at_the_next_entry() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..20 {
            std::fs::create_dir(dir.path().join(i.to_string())).unwrap();
        }
        let asked = AtomicUsize::new(0);
        let wanted = || asked.fetch_add(1, Ordering::Relaxed) < 3;
        assert!(
            list_folder(dir.path(), &only_shown(), &wanted)
                .unwrap()
                .entries
                .is_empty()
        );
        assert_eq!(asked.into_inner(), 4);
    }

    #[test]
    fn it_knows_whether_opening_the_folder_shows_something() {
        let cases: [(&[&str], &[&str], bool); 6] = [
            (&[], &[], false),
            (&["a", "b"], &[], false),
            (&["a"], &["notes.txt", "b.zip"], false),
            (&[], &["photo.PNG"], true),
            (&[], &[".hidden.png"], true),
            // Opening goes by the name, too.
            (&["folder.png"], &[], true),
        ];
        for (folders, files, has_media) in cases {
            let dir = tempfile::tempdir().unwrap();
            for folder in folders {
                std::fs::create_dir(dir.path().join(folder)).unwrap();
            }
            for file in files {
                create_hidden(&dir.path().join(file), file.starts_with('.'));
            }
            let contents = list_folder(dir.path(), &only_shown(), &|| true).unwrap();
            assert_eq!(contents.has_media, has_media, "{folders:?} {files:?}");
            let opened = crate::nav::scan_directory(dir.path()).unwrap();
            assert_eq!(!opened.is_empty(), has_media, "{folders:?} {files:?}");
        }
    }

    /// An empty file, with the hidden attribute on Windows if it is `hidden`.
    fn create_hidden(path: &Path, hidden: bool) {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::attributes(&mut options, if hidden { 2 } else { 0 });
        #[cfg(not(windows))]
        let _ = hidden;
        options.open(path).unwrap();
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
            let scope = Scope {
                show_hidden,
                ..only_shown()
            };
            let mut names = names(&list_folder(dir.path(), &scope, &|| true).unwrap().entries);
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
        let all = drive_entries((1 << 26) - 1, &[], &places::drives());
        assert_eq!(all.len(), 26);
        assert_eq!(names(&all)[25], r"Z:\");

        let connected = [r"\\nas\IPC$", r"\\NAS\music", r"\\attic\x"].map(String::from);
        let open = |open: &str| names(&drive_entries(0b1100, &connected, Path::new(open)));
        assert_eq!(open(r"\\Nas"), [r"C:\", r"D:\", r"\\attic", r"\\nas"]);
        let unreported = [r"C:\", r"D:\", r"\\attic", r"\\cellar", r"\\nas"];
        assert_eq!(open(r"\\cellar"), unreported);
    }

    #[cfg(windows)]
    #[test]
    fn administrative_shares_are_hidden_unless_they_lead_to_the_start() {
        let listed = |show_hidden, start: &str| {
            let start = start.into();
            let scope = Scope { show_hidden, start };
            let shares = ["photos", "C$", "D$", "art"].map(String::from).to_vec();
            names(&share_entries(
                shares,
                scope.shows_hidden(Path::new(r"\\nas")),
            ))
        };
        assert_eq!(listed(false, r"C:\pics"), ["art", "photos"]);
        assert_eq!(listed(false, r"\\NAS\c$\pics"), ["art", "C$", "photos"]);
        assert_eq!(listed(true, r"C:\pics").len(), 4);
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

    type List = dyn Fn(&Path, &dyn Fn() -> bool) -> io::Result<Contents> + Send + Sync;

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
                    Ok(Contents::default())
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
        let (other, _other_read) = read(elsewhere.clone(), turn(&elsewhere), |_, _| {
            Ok(Contents::default())
        });
        assert!(result(other).await.is_some());

        for _ in 0..2 {
            server.release.send(()).unwrap();
        }
        assert!(again.await.unwrap().is_some());
    }
}
