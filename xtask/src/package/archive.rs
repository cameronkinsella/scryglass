//! The slim binary archive: zip on Windows, tar.gz on Unix. The binary plus
//! the license notices, README, and an empty `data/` folder, under one
//! `scryglass-v{ver}-{target}/` folder so extraction yields a single tidy
//! directory.

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};

use super::{Ctx, bin_filename, stem};

/// Files placed in the slim archive.
const ARCHIVE_DOCS: &[&str] = &["LICENSE", "THIRD-PARTY.md", "README.md"];

/// Empty folder placed beside the binary. The app keeps its config and
/// thumbnails there when it exists, which makes the archive portable. Must
/// match the name `scryglass::config::data_dir` looks for.
const DATA_DIR: &str = "data";

/// License notices embedded in every OS application bundle (LGPL/BSD/UnRAR
/// terms require these to travel with the binary).
#[allow(dead_code)] // used only by the Linux/macOS builders
pub const NOTICES: &[&str] = &["LICENSE", "THIRD-PARTY.md"];

/// Build the slim archive and return its path.
pub fn slim(ctx: &Ctx) -> Result<PathBuf> {
    let folder = stem(&ctx.version, &ctx.target);
    if cfg!(windows) {
        zip(ctx, &folder)
    } else {
        targz(ctx, &folder)
    }
}

fn zip(ctx: &Ctx, folder: &str) -> Result<PathBuf> {
    use zip::write::SimpleFileOptions;

    let out = ctx.dist.join(format!("{folder}.zip"));
    let file = File::create(&out).with_context(|| format!("create {}", out.display()))?;
    let mut zw = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    zw.start_file(format!("{folder}/{}", bin_filename()), opts)?;
    zw.write_all(&fs::read(&ctx.bin)?)?;

    for doc in ARCHIVE_DOCS {
        zw.start_file(format!("{folder}/{doc}"), opts)?;
        zw.write_all(&fs::read(ctx.root.join(doc)).with_context(|| format!("read {doc}"))?)?;
    }
    zw.add_directory(format!("{folder}/{DATA_DIR}"), opts)?;
    zw.finish()?;
    Ok(out)
}

fn targz(ctx: &Ctx, folder: &str) -> Result<PathBuf> {
    use flate2::Compression;
    use flate2::write::GzEncoder;

    let out = ctx.dist.join(format!("{folder}.tar.gz"));
    let file = File::create(&out).with_context(|| format!("create {}", out.display()))?;
    let mut tar = tar::Builder::new(GzEncoder::new(file, Compression::default()));

    let exe = fs::read(&ctx.bin)?;
    add(
        &mut tar,
        &format!("{folder}/{}", bin_filename()),
        &exe,
        0o755,
    )?;
    for doc in ARCHIVE_DOCS {
        let data = fs::read(ctx.root.join(doc)).with_context(|| format!("read {doc}"))?;
        add(&mut tar, &format!("{folder}/{doc}"), &data, 0o644)?;
    }
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Directory);
    header.set_size(0);
    header.set_mode(0o755);
    tar.append_data(
        &mut header,
        format!("{folder}/{DATA_DIR}/"),
        std::io::empty(),
    )?;
    tar.into_inner()?.finish()?;
    Ok(out)
}

/// Append one in-memory file to a tar with an explicit mode, so the executable
/// bit survives regardless of the host that builds the archive.
fn add<W: Write>(tar: &mut tar::Builder<W>, path: &str, data: &[u8], mode: u32) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(mode);
    tar.append_data(&mut header, path, data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = "scryglass-v1.2.3-test";

    /// A context over a throwaway workspace holding a stand-in binary and docs.
    fn fixture() -> (tempfile::TempDir, Ctx) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        for name in ARCHIVE_DOCS.iter().copied().chain([bin_filename()]) {
            fs::write(root.join(name), name).unwrap();
        }
        let ctx = Ctx {
            version: "1.2.3".into(),
            target: "test".into(),
            bin: root.join(bin_filename()),
            dist: root.clone(),
            root,
        };
        (dir, ctx)
    }

    /// Everything the archive should hold, as `(path, is_dir)`, sorted.
    fn expected() -> Vec<(String, bool)> {
        let mut entries: Vec<_> = ARCHIVE_DOCS
            .iter()
            .copied()
            .chain([bin_filename()])
            .map(|name| (format!("{FOLDER}/{name}"), false))
            .chain([(format!("{FOLDER}/data/"), true)])
            .collect();
        entries.sort();
        entries
    }

    #[test]
    fn zip_holds_the_binary_docs_and_an_empty_data_folder() {
        let (_dir, ctx) = fixture();
        let file = File::open(zip(&ctx, FOLDER).unwrap()).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut entries: Vec<_> = (0..archive.len())
            .map(|i| {
                let entry = archive.by_index(i).unwrap();
                (entry.name().unwrap().into_owned(), entry.is_dir())
            })
            .collect();
        entries.sort();
        assert_eq!(entries, expected());
    }

    #[test]
    fn targz_unpacks_to_a_runnable_binary_docs_and_an_empty_data_folder() {
        let (_dir, ctx) = fixture();
        let file = File::open(targz(&ctx, FOLDER).unwrap()).unwrap();
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
        let mut entries = Vec::new();
        for entry in archive.entries().unwrap() {
            let entry = entry.unwrap();
            let path = String::from_utf8(entry.path_bytes().into_owned()).unwrap();
            let is_dir = entry.header().entry_type().is_dir();
            // A folder needs the execute bit too, or nothing in it can be opened.
            if is_dir || path.ends_with(bin_filename()) {
                assert_eq!(entry.header().mode().unwrap(), 0o755, "{path}");
            }
            entries.push((path, is_dir));
        }
        entries.sort();
        assert_eq!(entries, expected());
    }
}
