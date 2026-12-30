//! Pictures made from the user's files, saved on local disk so they need not be
//! made again. Holds the filmstrip's thumbnails and the gallery's copies, each
//! in a folder and format of its own.
//!
//! Layout: `<root>/<bucket>/<entry>.<extension>`. The bucket hashes the folder
//! or archive a file is in, the entry its name. An entry starts with its
//! format's mark and the [`Stamp`] of the file it was made from, and stops
//! matching when the file changes. An entry of an older format, or a damaged
//! one, counts as missing.
//!
//! Entries go when their file does ([`DiskStore::reconcile`]), when unused for
//! 90 days, and, least recently used first, when the store is over its limit.
//! That covers whatever an older version left behind too.
//!
//! Everything here blocks, so run it on a worker.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{Cursor, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use image::{ExtendedColorType, ImageEncoder};

use super::stamp::Stamp;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Entries unused for longer are deleted.
const TTL: Duration = Duration::from_secs(90 * DAY.as_secs());

/// Before each entry's own data.
const HEAD: usize = 4 + Stamp::LEN;

/// What tells the entries of one store from any others.
#[derive(Debug, Clone, Copy)]
pub struct Format {
    pub extension: &'static str,
    /// Changes with the layout of the data.
    pub mark: [u8; 4],
}

/// Clones share one index and limit.
#[derive(Debug, Clone)]
pub struct DiskStore {
    root: PathBuf,
    format: Format,
    limit: Arc<AtomicU64>,
    index: SharedIndex,
}

/// Built from the folder the first time it's needed.
pub type SharedIndex = Arc<Mutex<Option<Index>>>;

/// The hashes of a container and of a name in it.
type Key = (u64, u64);

#[derive(Debug, Default)]
pub struct Index {
    entries: HashMap<Key, Entry>,
    bytes: u64,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    bytes: u64,
    used: SystemTime,
}

impl Index {
    fn insert(&mut self, key: Key, bytes: u64) {
        let used = SystemTime::now();
        self.add(key, Entry { bytes, used });
    }

    fn add(&mut self, key: Key, entry: Entry) {
        self.bytes += entry.bytes;
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes;
        }
    }

    fn remove(&mut self, key: Key) {
        if let Some(old) = self.entries.remove(&key) {
            self.bytes -= old.bytes;
        }
    }
}

impl DiskStore {
    /// Creates nothing until an entry is stored.
    pub fn new(root: PathBuf, format: Format, limit: u64, index: SharedIndex) -> Self {
        Self {
            root,
            format,
            limit: Arc::new(AtomicU64::new(limit)),
            index,
        }
    }

    /// Takes effect at the next [`Self::tidy`] or [`Self::store`].
    #[cfg(any(feature = "gallery", test))]
    pub fn set_limit(&self, limit: u64) {
        self.limit.store(limit, Ordering::Relaxed);
    }

    fn limit(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    fn path(&self, (bucket, entry): Key) -> PathBuf {
        let name = format!("{entry:016x}.{}", self.format.extension);
        self.root.join(format!("{bucket:016x}")).join(name)
    }

    /// The hash in the name of an entry's file.
    fn entry_in(&self, name: &OsStr) -> Option<u64> {
        let (hash, extension) = name.to_str()?.split_once('.')?;
        parse_hash(hash).filter(|_| extension == self.format.extension)
    }

    /// List the folder, deleting what has been unused for [`TTL`].
    fn scan(&self) -> Index {
        let now = SystemTime::now();
        let mut index = Index::default();
        for bucket in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let hash = bucket.file_name().to_str().and_then(parse_hash);
            for file in fs::read_dir(bucket.path()).into_iter().flatten().flatten() {
                let Ok(meta) = file.metadata() else {
                    continue;
                };
                let used = meta.modified().unwrap_or(now);
                if now.duration_since(used).unwrap_or_default() > TTL {
                    let _ = fs::remove_file(file.path());
                } else if let Some(bucket) = hash
                    && let Some(entry) = self.entry_in(&file.file_name())
                {
                    let bytes = meta.len();
                    index.add((bucket, entry), Entry { bytes, used });
                }
            }
            // Fails unless expiry emptied it.
            let _ = fs::remove_dir(bucket.path());
        }
        index
    }

    /// Delete the least recently used until the limit is met.
    fn trim(&self, index: &mut Index) {
        if index.bytes <= self.limit() {
            return;
        }
        let entries = index.entries.iter();
        let mut oldest: BinaryHeap<_> = entries
            .map(|(key, entry)| Reverse((entry.used, *key)))
            .collect();
        while index.bytes > self.limit()
            && let Some(Reverse((_, key))) = oldest.pop()
        {
            match fs::remove_file(self.path(key)) {
                Err(e) if e.kind() != ErrorKind::NotFound => {}
                _ => index.remove(key),
            }
        }
    }

    /// Delete expired entries and whatever is over the limit.
    pub fn tidy(&self) {
        if let Ok(mut index) = self.index.lock() {
            self.trim(index.get_or_insert_with(|| self.scan()));
        }
    }

    /// The entry of this version of a file, as `read` takes it from the data.
    pub fn load<T>(
        &self,
        container: &Path,
        name: &OsStr,
        stamp: Stamp,
        read: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<T> {
        let key = key(container, name);
        let bytes = fs::read(self.path(key)).ok()?;
        let (head, data) = bytes.split_at_checked(HEAD)?;
        let entry = read(data).filter(|_| self.is_current(head, stamp))?;
        self.refresh_last_used(key);
        Some(entry)
    }

    /// The first `N` bytes of the data, which doesn't count as using the entry.
    pub fn peek<const N: usize>(
        &self,
        container: &Path,
        name: &OsStr,
        stamp: Stamp,
    ) -> Option<[u8; N]> {
        let mut file = fs::File::open(self.path(key(container, name))).ok()?;
        let mut head = [0; HEAD];
        file.read_exact(&mut head).ok()?;
        let mut data = [0; N];
        file.read_exact(&mut data).ok()?;
        self.is_current(&head, stamp).then_some(data)
    }

    /// Whether there is an entry for this version of a file, marking it as used
    /// without reading its data.
    pub fn refresh(&self, container: &Path, name: &OsStr, stamp: Stamp) -> bool {
        let found = self.peek::<0>(container, name, stamp).is_some();
        if found {
            self.refresh_last_used(key(container, name));
        }
        found
    }

    fn is_current(&self, head: &[u8], stamp: Stamp) -> bool {
        head[..4] == self.format.mark && head[4..] == stamp.to_bytes()
    }

    /// Set the date an entry was last used to now, at most once a day so that
    /// reading doesn't keep writing.
    fn refresh_last_used(&self, key: Key) {
        let path = self.path(key);
        let used = fs::metadata(&path).and_then(|meta| meta.modified());
        let now = SystemTime::now();
        if used.is_ok_and(|used| now.duration_since(used).is_ok_and(|age| age > DAY))
            && let Ok(file) = fs::File::options().write(true).open(&path)
        {
            let _ = file.set_modified(now);
            if let Ok(mut index) = self.index.lock()
                && let Some(entry) = index.as_mut().and_then(|i| i.entries.get_mut(&key))
            {
                entry.used = now;
            }
        }
    }

    /// Save `data`, unless it alone is over the limit. Returns whether it was
    /// saved.
    pub fn store(&self, container: &Path, name: &OsStr, stamp: Stamp, data: &[u8]) -> bool {
        let bytes = (HEAD + data.len()) as u64;
        if bytes > self.limit() {
            return false;
        }
        let key = key(container, name);
        let path = self.path(key);
        let entry = [&self.format.mark, &stamp.to_bytes()[..], data].concat();
        // Written whole before it takes the entry's name, so a reader never
        // sees half of one.
        let written = fs::create_dir_all(path.with_file_name("")).and_then(|()| {
            let unfinished = path.with_extension("tmp");
            fs::write(&unfinished, entry)?;
            fs::rename(&unfinished, &path)
        });
        if written.is_ok()
            && let Ok(mut index) = self.index.lock()
        {
            let index = index.get_or_insert_with(|| self.scan());
            index.insert(key, bytes);
            self.trim(index);
        }
        written.is_ok()
    }

    /// Delete the entries of files no longer in a folder or archive, given the
    /// names that are.
    pub fn reconcile<'a>(&self, container: &Path, live: impl IntoIterator<Item = &'a OsStr>) {
        let bucket = hash(container.as_os_str());
        let Ok(files) = fs::read_dir(self.root.join(format!("{bucket:016x}"))) else {
            return;
        };
        let live: HashSet<u64> = live.into_iter().map(hash).collect();
        for file in files.flatten() {
            match self.entry_in(&file.file_name()) {
                Some(entry) if live.contains(&entry) => {}
                Some(entry) => self.delete((bucket, entry)),
                None => {
                    let _ = fs::remove_file(file.path());
                }
            }
        }
    }

    /// Delete the entry of a file that was changed, deleted or renamed.
    pub fn remove(&self, container: &Path, name: &OsStr) {
        self.delete(key(container, name));
    }

    fn delete(&self, key: Key) {
        let _ = fs::remove_file(self.path(key));
        if let Ok(mut index) = self.index.lock()
            && let Some(index) = index.as_mut()
        {
            index.remove(key);
        }
    }

    /// Delete everything.
    pub fn clear(&self) {
        let _ = fs::remove_dir_all(&self.root);
        if let Ok(mut index) = self.index.lock() {
            *index = None;
        }
    }

    /// Bytes used on disk.
    pub fn total_size(&self) -> u64 {
        size_of(&self.root)
    }
}

/// Bytes used by the store in `root`.
pub fn size_of(root: &Path) -> u64 {
    let buckets = fs::read_dir(root).into_iter().flatten().flatten();
    buckets
        .filter_map(|bucket| fs::read_dir(bucket.path()).ok())
        .flat_map(|files| files.flatten())
        .filter_map(|file| file.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

fn key(container: &Path, name: &OsStr) -> Key {
    (hash(container.as_os_str()), hash(name))
}

fn parse_hash(name: &str) -> Option<u64> {
    u64::from_str_radix(name, 16).ok()
}

/// FNV-1a, 64 bits. The standard library's hasher can change between releases.
/// See <http://www.isthe.com/chongo/tech/comp/fnv/>.
fn hash(name: &OsStr) -> u64 {
    let bytes = name.to_string_lossy();
    bytes.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Append RGBA `pixels` to an entry's data as QOI.
pub fn write_pixels(data: &mut Vec<u8>, size: (u32, u32), pixels: &[u8]) -> Option<()> {
    image::codecs::qoi::QoiEncoder::new(data)
        .write_image(pixels, size.0, size.1, ExtendedColorType::Rgba8)
        .ok()
}

pub fn read_pixels(qoi: &[u8]) -> Option<((u32, u32), Vec<u8>)> {
    let reader = image::ImageReader::with_format(Cursor::new(qoi), image::ImageFormat::Qoi);
    let image = reader.decode().ok()?.into_rgba8();
    Some((image.dimensions(), image.into_raw()))
}

/// A width and height as an entry's data starts with them.
pub fn size_to_bytes((width, height): (u32, u32)) -> [u8; 8] {
    (u64::from(width) | u64::from(height) << 32).to_le_bytes()
}

pub fn size_from_bytes(bytes: [u8; 8]) -> (u32, u32) {
    let both = u64::from_le_bytes(bytes);
    (both as u32, (both >> 32) as u32)
}

#[cfg(test)]
pub mod tests {
    use tempfile::TempDir;

    use super::*;

    const FOLDER: &str = "photos";
    const FORMAT: Format = Format {
        extension: "one",
        mark: *b"ONE1",
    };
    const DATA: &[u8] = b"some data";
    const EACH: u64 = (HEAD + DATA.len()) as u64;

    struct Fixture {
        _dir: TempDir,
        store: DiskStore,
    }

    fn fixture(limit: u64) -> Fixture {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("store");
        let store = DiskStore::new(root, FORMAT, limit, Arc::default());
        Fixture { _dir: dir, store }
    }

    fn stamp() -> Stamp {
        Stamp::new(1, 1)
    }

    impl DiskStore {
        /// Make an entry look last used `ago`, then forget the index.
        pub fn age(&self, container: &Path, name: &str, ago: Duration) {
            let path = self.path(key(container, OsStr::new(name)));
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(SystemTime::now() - ago).unwrap();
            *self.index.lock().unwrap() = None;
        }

        pub fn last_used(&self, container: &Path, name: &str) -> SystemTime {
            let path = self.path(key(container, OsStr::new(name)));
            fs::metadata(path).unwrap().modified().unwrap()
        }

        /// Overwrite an entry's file.
        pub fn replace(&self, container: &Path, name: &str, bytes: &[u8]) {
            let path = self.path(key(container, OsStr::new(name)));
            fs::write(path, bytes).unwrap();
        }
    }

    impl Fixture {
        fn save(&self, name: &str) -> bool {
            self.store
                .store(Path::new(FOLDER), OsStr::new(name), stamp(), DATA)
        }

        fn load(&self, name: &str, stamp: Stamp) -> Option<Vec<u8>> {
            let whole = |data: &[u8]| Some(data.to_vec());
            self.store
                .load(Path::new(FOLDER), OsStr::new(name), stamp, whole)
        }

        fn has(&self, name: &str) -> bool {
            let key = key(Path::new(FOLDER), OsStr::new(name));
            self.store.path(key).exists()
        }

        fn age(&self, name: &str, ago: Duration) {
            self.store.age(Path::new(FOLDER), name, ago);
        }
    }

    #[test]
    fn an_entry_comes_back_until_its_file_changes() {
        let f = fixture(u64::MAX);
        assert!(f.save("a"));
        let (folder, name) = (Path::new(FOLDER), OsStr::new("a"));
        assert_eq!(f.load("a", stamp()).unwrap(), DATA);
        assert_eq!(f.store.peek(folder, name, stamp()), Some(*b"some"));
        assert!(f.store.refresh(folder, name, stamp()));
        for changed in [Stamp::new(2, 1), Stamp::new(1, 2)] {
            assert_eq!(f.load("a", changed), None);
            assert_eq!(f.store.peek::<4>(folder, name, changed), None);
            assert!(!f.store.refresh(folder, name, changed));
        }
        assert_eq!(f.load("b", stamp()), None);
        let elsewhere = f.store.peek::<4>(Path::new("other"), name, stamp());
        assert_eq!(elsewhere, None);
    }

    #[test]
    fn an_edit_within_a_second_that_keeps_the_size_is_a_change() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.png");
        fs::write(&path, b"one").unwrap();
        let date = SystemTime::UNIX_EPOCH + DAY;
        let at = |millis| {
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(date + Duration::from_millis(millis))
                .unwrap();
            Stamp::of(&path).unwrap()
        };
        assert_eq!(at(100), at(100));
        assert_ne!(at(100), at(200));
    }

    #[test]
    fn a_damaged_or_older_entry_is_a_miss() {
        let f = fixture(u64::MAX);
        f.save("a");
        let good = [&FORMAT.mark, &stamp().to_bytes()[..], DATA].concat();
        let folder = Path::new(FOLDER);
        let older = [b"ONE0", &good[4..]].concat();
        for bytes in [&good[..0], &good[..HEAD - 1], &older] {
            f.store.replace(folder, "a", bytes);
            assert_eq!(f.load("a", stamp()), None);
            assert!(!f.store.refresh(folder, OsStr::new("a"), stamp()));
        }
        f.store.replace(folder, "a", &good);
        assert_eq!(f.load("a", stamp()).unwrap(), DATA);
    }

    #[test]
    fn the_least_recently_used_go_first() {
        let f = fixture(3 * EACH);
        for (name, days) in [("a", 2), ("b", 4), ("c", 3)] {
            assert!(f.save(name));
            f.age(name, DAY * days);
        }
        // Loading makes "b" the newest, so "c" is now the oldest.
        assert!(f.load("b", stamp()).is_some());
        assert!(f.save("d"));
        let kept = ["a", "b", "c", "d"].map(|name| f.has(name));
        assert_eq!(kept, [true, true, false, true]);
    }

    #[test]
    fn using_an_entry_updates_its_date_once_a_day() {
        let f = fixture(u64::MAX);
        f.save("a");
        let folder = Path::new(FOLDER);
        let uses: [fn(&Fixture); 2] = [
            |f| assert!(f.load("a", stamp()).is_some()),
            |f| {
                let name = OsStr::new("a");
                assert!(f.store.refresh(Path::new(FOLDER), name, stamp()));
            },
        ];
        for use_it in uses {
            f.age("a", DAY / 2);
            let before = f.store.last_used(folder, "a");
            use_it(&f);
            assert_eq!(f.store.last_used(folder, "a"), before);
            f.age("a", DAY * 2);
            use_it(&f);
            assert!(f.store.last_used(folder, "a") > before);
        }
    }

    #[test]
    fn nothing_larger_than_the_limit_is_saved() {
        for limit in [0, 1, EACH - 1] {
            let f = fixture(limit);
            assert!(!f.save("a"), "limit {limit}");
            assert!(!f.store.root.exists(), "limit {limit}");
        }
        assert!(fixture(EACH).save("a"));
    }

    #[test]
    fn tidying_applies_a_lower_limit_and_drops_expired_entries() {
        let f = fixture(u64::MAX);
        for name in ["a", "b", "c", "old format"] {
            f.save(name);
        }
        let folder = Path::new(FOLDER);
        f.store.replace(folder, "old format", b"ONE0 and more");
        let expired = TTL + DAY;
        f.age("a", expired);
        f.age("old format", expired);
        f.age("b", Duration::from_secs(60));
        f.store.tidy();
        assert_eq!(["a", "b", "c"].map(|n| f.has(n)), [false, true, true]);
        assert!(!f.has("old format"));
        f.store.set_limit(EACH);
        f.store.tidy();
        assert_eq!(["b", "c"].map(|n| f.has(n)), [false, true]);
    }

    #[test]
    fn entries_of_missing_files_are_deleted() {
        let f = fixture(u64::MAX);
        for name in ["a", "b", "c"] {
            f.save(name);
        }
        let folder = Path::new(FOLDER);
        f.store.reconcile(folder, ["a", "b"].map(OsStr::new));
        f.store.remove(folder, OsStr::new("a"));
        assert_eq!(["a", "b", "c"].map(|n| f.has(n)), [false, true, false]);
        let index = f.store.index.lock().unwrap().as_ref().unwrap().bytes;
        assert_eq!((index, f.store.total_size()), (EACH, EACH));
        f.store.clear();
        assert!(!f.has("b"));
        assert_eq!(f.store.total_size(), 0);
        assert!(f.save("b"));
    }

    #[test]
    fn pixels_and_sizes_survive() {
        let pixels: Vec<u8> = (0..6 * 4 * 4).collect();
        let mut data = Vec::new();
        write_pixels(&mut data, (6, 4), &pixels).unwrap();
        assert_eq!(read_pixels(&data), Some(((6, 4), pixels)));
        assert_eq!(read_pixels(&data[..3]), None);
        assert_eq!(size_from_bytes(size_to_bytes((7, 9))), (7, 9));
    }
}
