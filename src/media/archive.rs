//! Browsing images inside archives (zip, tar, 7z, rar).
//!
//! An [`ArchiveIndex`] lists an archive's image entries once, then serves
//! entry bytes on demand. Entry names act as the navigation paths. The
//! rest of the app keys caches and messages by `PathBuf` exactly as it
//! does for directories on disk.
//!
//! Random access cost varies by format: zip is cheap, tar and solid 7z
//! re-scan from the start of the archive per read, rar walks headers.
//! Reads run on blocking worker threads either way.

use std::collections::HashMap;
#[cfg(feature = "gallery")]
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

#[cfg(feature = "rar")]
use anyhow::Context;
use anyhow::{Result, anyhow};

use crate::config::AppConfig;
use crate::i18n::fl;
use crate::media::stamp::Stamp;

/// Archive container formats we can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Zip,
    Tar,
    TarGz,
    SevenZ,
    #[cfg(feature = "rar")]
    Rar,
}

/// Returns true if the path looks like a supported archive.
pub fn is_archive(path: &Path) -> bool {
    kind_of(path).is_some()
}

fn kind_of(path: &Path) -> Option<Kind> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let ext = name.rsplit('.').next()?;
    match ext {
        "zip" | "cbz" => Some(Kind::Zip),
        "tar" => Some(Kind::Tar),
        "tgz" => Some(Kind::TarGz),
        "gz" if name.ends_with(".tar.gz") => Some(Kind::TarGz),
        "7z" | "cb7" => Some(Kind::SevenZ),
        #[cfg(feature = "rar")]
        "rar" | "cbr" => Some(Kind::Rar),
        _ => None,
    }
}

/// Cap on buffer pre-reservation from a header-declared entry size. The
/// header is untrusted, so a corrupt multi-GB size must not drive
/// `with_capacity` (an allocation failure aborts the process). Reads
/// reserve at most this much and let `read_to_end` grow with real data.
const MAX_ENTRY_PREALLOC: u64 = 8 * 1024 * 1024;

/// A read buffer pre-sized from an untrusted declared size, clamped.
fn entry_buf(declared: u64) -> Vec<u8> {
    Vec::with_capacity(declared.min(MAX_ENTRY_PREALLOC) as usize)
}

/// Metadata for one image entry inside an archive.
#[derive(Debug, Clone)]
struct Entry {
    /// The entry's name exactly as stored in the archive.
    name: String,
    /// Uncompressed size in bytes.
    size: u64,
}

/// An opened archive: its image entry listing plus on-demand entry reads.
#[derive(Debug)]
pub struct ArchiveIndex {
    pub archive_path: PathBuf,
    kind: Kind,
    /// Keyed by the entry-name-as-path used for navigation.
    entries: HashMap<PathBuf, Entry>,
}

impl ArchiveIndex {
    /// List the archive's image entries. Blocking, run on a worker.
    pub fn open(path: &Path) -> Result<Self> {
        let kind = kind_of(path).ok_or_else(|| anyhow!(fl!("error-not-an-archive")))?;
        let listing = match kind {
            Kind::Zip => list_zip(path)?,
            Kind::Tar => list_tar(open_tar(path)?)?,
            Kind::TarGz => list_tar(open_tar_gz(path)?)?,
            Kind::SevenZ => list_7z(path)?,
            #[cfg(feature = "rar")]
            Kind::Rar => list_rar(path)?,
        };

        let entries = listing
            .into_iter()
            .filter(|e| AppConfig::is_supported(Path::new(&e.name)))
            .map(|e| (PathBuf::from(&e.name), e))
            .collect();

        Ok(Self {
            archive_path: path.to_path_buf(),
            kind,
            entries,
        })
    }

    /// The image entries as navigation paths, in name order.
    pub fn image_entries(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self.entries.keys().cloned().collect();
        paths.sort_by(|a, b| crate::nav::name_cmp(a.as_os_str(), b.as_os_str()));
        paths
    }

    /// Borrow entry names for cleanup without allocating or sorting a listing.
    pub fn image_names(&self) -> impl Iterator<Item = &Path> {
        self.entries.keys().map(PathBuf::as_path)
    }

    /// Uncompressed size of an entry.
    pub fn entry_size(&self, entry: &Path) -> Option<u64> {
        self.entries.get(entry).map(|e| e.size)
    }

    /// Which version of an entry an archive with the stamp `archive` holds.
    pub fn entry_stamp(&self, entry: &Path, archive: Stamp) -> Stamp {
        Stamp {
            bytes: self.entry_size(entry).unwrap_or(archive.bytes),
            ..archive
        }
    }

    /// Read one entry's bytes. Blocking, run on a worker.
    pub fn read(&self, entry: &Path) -> Result<Vec<u8>> {
        let name = &self
            .entries
            .get(entry)
            .ok_or_else(|| anyhow!("no such entry in archive"))?
            .name;
        match self.kind {
            Kind::Zip => read_zip(&self.archive_path, name),
            Kind::Tar => read_tar(open_tar(&self.archive_path)?, name),
            Kind::TarGz => read_tar(open_tar_gz(&self.archive_path)?, name),
            Kind::SevenZ => read_7z(&self.archive_path, name),
            #[cfg(feature = "rar")]
            Kind::Rar => read_rar(&self.archive_path, name),
        }
    }

    /// Hand each of `entries` to `visit` in one pass over the archive, until it
    /// returns false. Reading them one by one would unpack a solid archive again
    /// for each. A zip follows the order given, the others their own, and no
    /// other entry is unpacked unless the format leaves no choice. Blocking, run
    /// on a worker.
    #[cfg(feature = "gallery")]
    pub fn walk(
        &self,
        entries: &[&Path],
        mut visit: impl FnMut(&Path, &mut dyn Read) -> bool,
    ) -> Result<()> {
        let mut wanted = Wanted(entries.iter().copied().collect());
        if wanted.0.is_empty() {
            return Ok(());
        }
        let mut visit = |name: &str, reader: &mut dyn Read| visit(Path::new(name), reader);
        match self.kind {
            Kind::Zip => {
                let file = BufReader::new(File::open(&self.archive_path)?);
                let mut archive = zip::ZipArchive::new(file)?;
                for entry in entries.iter().filter_map(|path| self.entries.get(*path)) {
                    if let Ok(mut file) = archive.by_name(&entry.name)
                        && !visit(&entry.name, &mut file)
                    {
                        break;
                    }
                }
                Ok(())
            }
            Kind::Tar => walk_tar(open_tar(&self.archive_path)?, &mut wanted, visit),
            Kind::TarGz => walk_tar(open_tar_gz(&self.archive_path)?, &mut wanted, visit),
            Kind::SevenZ => walk_7z(&self.archive_path, &mut wanted, visit),
            #[cfg(feature = "rar")]
            Kind::Rar => walk_rar(&self.archive_path, &mut wanted, visit),
        }
    }
}

/// The entries a walk still has to visit.
#[cfg(feature = "gallery")]
struct Wanted<'a>(HashSet<&'a Path>);

#[cfg(feature = "gallery")]
impl Wanted<'_> {
    /// Whether this is one of them, which it no longer is afterwards.
    fn take(&mut self, name: &str) -> bool {
        self.0.remove(Path::new(name))
    }

    fn is_done(&self) -> bool {
        self.0.is_empty()
    }
}

// --- zip ---

fn list_zip(path: &Path) -> Result<Vec<Entry>> {
    let mut archive = zip::ZipArchive::new(BufReader::new(File::open(path)?))?;
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let file = archive.by_index_raw(i)?;
        if !file.is_dir() {
            out.push(Entry {
                name: file.name()?.into_owned(),
                size: file.size(),
            });
        }
    }
    Ok(out)
}

fn read_zip(path: &Path, name: &str) -> Result<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(BufReader::new(File::open(path)?))?;
    let mut file = archive.by_name(name)?;
    let mut buf = entry_buf(file.size());
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

// --- tar / tar.gz ---

fn open_tar(path: &Path) -> Result<tar::Archive<BufReader<File>>> {
    Ok(tar::Archive::new(BufReader::new(File::open(path)?)))
}

fn open_tar_gz(path: &Path) -> Result<tar::Archive<flate2::read::GzDecoder<BufReader<File>>>> {
    Ok(tar::Archive::new(flate2::read::GzDecoder::new(
        BufReader::new(File::open(path)?),
    )))
}

fn list_tar<R: Read>(mut archive: tar::Archive<R>) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    for entry in archive.entries()? {
        let entry = entry?;
        if entry.header().entry_type().is_file() {
            out.push(Entry {
                name: entry.path()?.to_string_lossy().into_owned(),
                size: entry.header().size()?,
            });
        }
    }
    Ok(out)
}

fn read_tar<R: Read>(mut archive: tar::Archive<R>, name: &str) -> Result<Vec<u8>> {
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()?.to_string_lossy() == name {
            let mut buf = entry_buf(entry.header().size()?);
            entry.read_to_end(&mut buf)?;
            return Ok(buf);
        }
    }
    Err(anyhow!("entry not found in tar"))
}

#[cfg(feature = "gallery")]
fn walk_tar<R: Read>(
    mut archive: tar::Archive<R>,
    wanted: &mut Wanted<'_>,
    mut visit: impl FnMut(&str, &mut dyn Read) -> bool,
) -> Result<()> {
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        let visited = entry.header().entry_type().is_file() && wanted.take(&name);
        if visited && (!visit(&name, &mut entry) || wanted.is_done()) {
            break;
        }
    }
    Ok(())
}

// --- 7z ---

fn list_7z(path: &Path) -> Result<Vec<Entry>> {
    let archive = sevenz_rust2::Archive::open(path)?;
    Ok(archive
        .files
        .iter()
        .filter(|f| !f.is_directory())
        .map(|f| Entry {
            name: f.name().to_string(),
            size: f.size(),
        })
        .collect())
}

fn read_7z(path: &Path, name: &str) -> Result<Vec<u8>> {
    let mut reader = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())?;
    Ok(reader.read_file(name)?)
}

#[cfg(feature = "gallery")]
fn walk_7z(
    path: &Path,
    wanted: &mut Wanted<'_>,
    mut visit: impl FnMut(&str, &mut dyn Read) -> bool,
) -> Result<()> {
    use sevenz_rust2::EntryDecision;
    let mut reader = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())?;
    let solid = reader.archive().is_solid;
    reader.for_each_entries_with_decision(|entry, data| {
        let visited = !entry.is_directory() && wanted.take(entry.name());
        Ok(
            if visited && (!visit(entry.name(), data) || wanted.is_done()) {
                EntryDecision::Stop
            } else if solid {
                EntryDecision::Continue
            } else {
                // The entry has a block of its own, so its rest needn't be read.
                EntryDecision::SkipBlock
            },
        )
    })?;
    Ok(())
}

// --- rar ---

#[cfg(feature = "rar")]
fn list_rar(path: &Path) -> Result<Vec<Entry>> {
    let archive = unrar::Archive::new(path)
        .open_for_listing()
        .context("open rar")?;
    let mut out = Vec::new();
    for header in archive {
        let header = header.context("read rar header")?;
        if header.is_file() {
            out.push(Entry {
                name: header.filename.to_string_lossy().into_owned(),
                size: header.unpacked_size,
            });
        }
    }
    Ok(out)
}

#[cfg(feature = "rar")]
fn read_rar(path: &Path, name: &str) -> Result<Vec<u8>> {
    let mut archive = unrar::Archive::new(path)
        .open_for_processing()
        .context("open rar")?;
    while let Some(header) = archive.read_header().context("read rar header")? {
        if header.entry().filename.to_string_lossy() == name {
            let (data, _rest) = header.read().context("read rar entry")?;
            return Ok(data);
        }
        archive = header.skip().context("skip rar entry")?;
    }
    Err(anyhow!("entry not found in rar"))
}

#[cfg(all(feature = "rar", feature = "gallery"))]
fn walk_rar(
    path: &Path,
    wanted: &mut Wanted<'_>,
    mut visit: impl FnMut(&str, &mut dyn Read) -> bool,
) -> Result<()> {
    let mut archive = unrar::Archive::new(path)
        .open_for_processing()
        .context("open rar")?;
    while let Some(header) = archive.read_header().context("read rar header")? {
        let name = header.entry().filename.to_string_lossy().into_owned();
        if header.entry().is_file() && wanted.take(&name) {
            // The library only unpacks an entry as a whole.
            let (data, rest) = header.read().context("read rar entry")?;
            if !visit(&name, &mut data.as_slice()) || wanted.is_done() {
                break;
            }
            archive = rest;
        } else {
            archive = header.skip().context("skip rar entry")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use tempfile::TempDir;

    fn png_bytes() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 2, image::Rgba([9, 9, 9, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn write_zip(dir: &TempDir) -> PathBuf {
        let path = dir.path().join("photos.zip");
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for name in ["b10.png", "b2.png", "notes.txt", "sub/a.png"] {
            writer.start_file(name, options).unwrap();
            if name.ends_with(".png") {
                writer.write_all(&png_bytes()).unwrap();
            } else {
                writer.write_all(b"not an image").unwrap();
            }
        }
        writer.finish().unwrap();
        path
    }

    fn write_tar(dir: &TempDir) -> PathBuf {
        let path = dir.path().join("photos.tar");
        let mut builder = tar::Builder::new(File::create(&path).unwrap());
        let png = png_bytes();
        for name in ["x.png", "skip.txt", "y.png"] {
            let data: &[u8] = if name.ends_with(".png") {
                &png
            } else {
                b"text"
            };
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, data).unwrap();
        }
        builder.finish().unwrap();
        path
    }

    #[cfg(feature = "gallery")]
    #[test]
    fn walking_visits_each_image_once_and_stops_when_told() {
        let dir = TempDir::new().unwrap();
        let sevenz = dir.path().join("photos.7z");
        let source = dir.path().join("source");
        std::fs::create_dir(&source).unwrap();
        for name in ["one.png", "two.png", "skip.txt"] {
            std::fs::write(source.join(name), png_bytes()).unwrap();
        }
        sevenz_rust2::compress_to_path(&source, &sevenz).unwrap();
        for (path, images) in [(write_zip(&dir), 3), (write_tar(&dir), 2), (sevenz, 2)] {
            let index = ArchiveIndex::open(&path).unwrap();
            let entries = index.image_entries();
            assert_eq!(entries.len(), images);
            let entries: Vec<_> = entries.iter().map(PathBuf::as_path).collect();
            let mut seen = Vec::new();
            index
                .walk(&entries, |entry, reader| {
                    // A partly read entry must not upset the next one.
                    let mut start = [0; 8];
                    reader.read_exact(&mut start).unwrap();
                    assert_eq!(start, png_bytes()[..8]);
                    seen.push(entry.to_path_buf());
                    true
                })
                .unwrap();
            if index.kind != Kind::Zip {
                seen.sort();
            }
            assert_eq!(seen, entries);

            let mut visits = 0;
            index
                .walk(&entries, |_, _| {
                    visits += 1;
                    false
                })
                .unwrap();
            assert_eq!(visits, 1);

            let last = entries[images - 1];
            let mut seen = Vec::new();
            index
                .walk(&[last], |entry, _| {
                    seen.push(entry.to_path_buf());
                    true
                })
                .unwrap();
            assert_eq!(seen, [last]);
        }
    }

    /// `a.mp4` in this archive fails its checksum, so it can't be unpacked.
    #[cfg(all(feature = "rar", feature = "gallery"))]
    #[test]
    fn walking_a_rar_unpacks_only_what_is_asked_for() {
        const RAR: &[u8] = b"Rar!\x1a\x07\x01\x003\x92\xb5\xe5\n\x01\x05\x06\x00\x05\x01\x01\
            \x80\x80\x00\xa9\x07T\x15\x15\x02\x02\x90\x00\x04\x90\x00\x20\xe1QN\x9f\x80\x00\x00\
            \x05a.mp4Not a real video\x9e\x0c\xb4%\x15\x02\x02\xc8\x00\x04\xc8\x00\x20\xcft\xd8\xb1\
            \x80\x00\x00\x05b.png\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x04\x00\x00\x00\
            \x02\x08\x00\x00\x00\x00Z\xc3\"\xbf\x00\x00\x00\x0fIDATx\xdac`dbfa\x00\x11\x00\x00d\
            \x00\x15\xf6\xb18*\x00\x00\x00\x00IEND\xaeB`\x82\x1dwVQ\x03\x05\x04\x00";
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.rar");
        std::fs::write(&path, RAR).unwrap();
        let index = ArchiveIndex::open(&path).unwrap();
        let walk = |name| {
            let mut read = Vec::new();
            index.walk(&[Path::new(name)], |_, entry| {
                entry.read_to_end(&mut read).is_ok()
            })?;
            Ok::<_, anyhow::Error>(read)
        };
        assert!(walk("b.png").unwrap().starts_with(b"\x89PNG"));
        #[cfg(feature = "video")]
        assert!(walk("a.mp4").is_err());
    }

    #[test]
    fn detects_archive_extensions() {
        assert!(is_archive(Path::new("a.zip")));
        assert!(is_archive(Path::new("comic.CBZ")));
        assert!(is_archive(Path::new("a.tar")));
        assert!(is_archive(Path::new("a.tar.gz")));
        assert!(is_archive(Path::new("a.tgz")));
        assert!(is_archive(Path::new("a.7z")));
        assert!(!is_archive(Path::new("a.png")));
        assert!(!is_archive(Path::new("a.gz"))); // bare .gz isn't browsable
    }

    #[test]
    fn zip_lists_only_images_naturally_sorted() {
        let dir = TempDir::new().unwrap();
        let index = ArchiveIndex::open(&write_zip(&dir)).unwrap();
        let names: Vec<String> = index
            .image_entries()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["b2.png", "b10.png", "sub/a.png"]);
    }

    #[test]
    fn zip_reads_entry_bytes() {
        let dir = TempDir::new().unwrap();
        let index = ArchiveIndex::open(&write_zip(&dir)).unwrap();
        let bytes = index.read(Path::new("b2.png")).unwrap();
        assert_eq!(bytes, png_bytes());
        assert_eq!(
            index.entry_size(Path::new("b2.png")),
            Some(png_bytes().len() as u64)
        );
    }

    #[test]
    fn a_zip_entry_whose_name_is_not_unicode_opens() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("mangled.zip");
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for name in ["a.png", "\u{e9}.png"] {
            writer.start_file(name, options).unwrap();
            writer.write_all(&png_bytes()).unwrap();
        }
        writer.finish().unwrap();
        // Older zip tools store names in a legacy code page, never valid UTF-8.
        let mut bytes = std::fs::read(&path).unwrap();
        for i in 0..bytes.len() - 6 {
            if bytes[i..].starts_with("\u{e9}.png".as_bytes()) {
                bytes[i..i + 2].fill(0xff);
            }
        }
        std::fs::write(&path, bytes).unwrap();

        let index = ArchiveIndex::open(&path).unwrap();
        let entries = index.image_entries();
        assert_eq!(entries.len(), 2);
        for entry in entries {
            assert_eq!(index.read(&entry).unwrap(), png_bytes(), "{entry:?}");
        }
    }

    #[test]
    fn zip_missing_entry_errors() {
        let dir = TempDir::new().unwrap();
        let index = ArchiveIndex::open(&write_zip(&dir)).unwrap();
        assert!(index.read(Path::new("nope.png")).is_err());
    }

    #[test]
    fn entry_buf_clamps_corrupt_declared_sizes() {
        // A lying header must not drive the reservation past the clamp.
        assert!(entry_buf(u64::MAX).capacity() < 2 * MAX_ENTRY_PREALLOC as usize);
        // Honest small sizes still get their exact reservation.
        assert!(entry_buf(64).capacity() >= 64);
    }

    #[test]
    fn tar_lists_and_reads() {
        let dir = TempDir::new().unwrap();
        let index = ArchiveIndex::open(&write_tar(&dir)).unwrap();
        let entries = index.image_entries();
        assert_eq!(entries, ["x.png", "y.png"].map(PathBuf::from));
        assert_eq!(index.read(Path::new("x.png")).unwrap(), png_bytes());
    }
}
