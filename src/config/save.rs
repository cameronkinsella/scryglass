//! Saving small files, such as the settings, atomically and in order.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::io::AsyncWriteExt as _;
use tokio::sync::Mutex;

static LAST_TICKET: AtomicU64 = AtomicU64::new(0);

/// The newest ticket whose write reached each file. Keyed by path only so tests
/// on temp files stay independent.
static WRITTEN: LazyLock<Mutex<HashMap<PathBuf, u64>>> = LazyLock::new(Default::default);

/// Takes the next place in line for [`write`]. Take it where the change is made
/// and not in the future that writes it, since futures can run out of order.
pub(crate) fn ticket() -> u64 {
    LAST_TICKET.fetch_add(1, Ordering::SeqCst) + 1
}

/// Replaces the file at `path`: writes a unique temp file, then renames it over
/// the target, so a reader never sees a half-written file. Does nothing if this
/// ticket or a newer one was already written, since that would bring back old
/// contents.
///
/// # Errors
///
/// The file keeps its old contents if it can't be replaced.
pub(crate) async fn write(path: &Path, text: &str, ticket: u64) -> io::Result<()> {
    // Held for the whole write, so renames cannot land out of ticket order.
    let mut written = WRITTEN.lock().await;
    if written.get(path).copied().unwrap_or(0) >= ticket {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let tmp = path.with_extension(format!("toml.{ticket}.tmp"));
    let replaced = async {
        let mut file = tokio::fs::File::create(&tmp).await?;
        file.write_all(text.as_bytes()).await?;
        // Without this a crash right after the rename can leave the name on a
        // file whose data never reached the disk.
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&tmp, path).await
    }
    .await;
    if replaced.is_ok() {
        written.insert(path.to_path_buf(), ticket);
    } else {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_stale_save_cannot_overwrite_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new folder/config.toml");
        let (older, newer) = (ticket(), ticket());
        write(&path, "newer", newer).await.unwrap();
        write(&path, "older", older).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "newer");
    }

    #[tokio::test]
    async fn saves_in_order_leave_the_newest_and_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for text in ["older", "newer"] {
            write(&path, text, ticket()).await.unwrap();
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "newer");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn a_failed_save_can_be_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        // A folder can't be replaced by a file.
        let path = dir.path().join("config.toml");
        std::fs::create_dir(&path).unwrap();
        let ticket = ticket();
        assert!(write(&path, "text", ticket).await.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        std::fs::remove_dir(&path).unwrap();
        write(&path, "text", ticket).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "text");
    }
}
