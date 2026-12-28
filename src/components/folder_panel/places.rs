//! The levels above a folder, up to the list of drives that Windows has in
//! place of a root.
//!
//! That list is the empty path, and a server is `\\name`. The path of an entry
//! in either is its name joined to theirs, as in any folder.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf, Prefix};

use crate::paths::same_path;

/// The list of drives and servers.
pub(super) fn drives() -> PathBuf {
    PathBuf::new()
}

pub(super) fn is_drives(dir: &Path) -> bool {
    dir.as_os_str().is_empty()
}

/// The name of the server that `dir` itself is, not one that it is on.
pub(super) fn server(dir: &Path) -> Option<&str> {
    let name = dir.to_str()?.strip_prefix(r"\\")?;
    (!name.is_empty() && !name.contains('\\')).then_some(name)
}

/// The level above `dir`.
pub(super) fn parent(dir: &Path) -> Option<PathBuf> {
    if server(dir).is_some() {
        return Some(drives());
    }
    if let Some(parent) = dir.parent() {
        return Some(parent.to_path_buf());
    }
    match prefix(dir)? {
        Prefix::UNC(server, _) | Prefix::VerbatimUNC(server, _) => {
            let mut path = OsString::from(r"\\");
            path.push(server);
            Some(path.into())
        }
        _ => Some(drives()),
    }
}

/// `dir` and every level above it.
pub(super) fn ancestors(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::iter::successors(Some(dir.to_path_buf()), |dir| parent(dir))
}

/// The entry of `dir` that leads down to `inside`.
pub(super) fn entry_towards(dir: &Path, inside: &Path) -> Option<OsString> {
    let leads_there = |level: &PathBuf| parent(level).is_some_and(|above| same_path(above, dir));
    Some(entry_name(&ancestors(inside).find(leads_there)?))
}

/// The server that `dir` is on.
#[cfg(windows)]
pub(super) fn server_of(dir: &Path) -> Option<PathBuf> {
    ancestors(dir).find(|place| server(place).is_some())
}

/// What `dir` is called in the listing of the level above.
pub(super) fn entry_name(dir: &Path) -> OsString {
    if server(dir).is_some() {
        return dir.into();
    }
    if let Some(name) = dir.file_name() {
        return name.to_owned();
    }
    match prefix(dir) {
        Some(Prefix::UNC(_, share) | Prefix::VerbatimUNC(_, share)) => share.to_owned(),
        Some(Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) => {
            format!("{}:\\", char::from(letter)).into()
        }
        _ => dir.into(),
    }
}

fn prefix(dir: &Path) -> Option<Prefix<'_>> {
    match dir.components().next()? {
        Component::Prefix(prefix) => Some(prefix.kind()),
        _ => None,
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn everything_leads_up_to_the_drives() {
        let above = |dir: &str| ancestors(Path::new(dir)).skip(1).collect::<Vec<_>>();
        let on_share = [r"\\nas\art\", r"\\nas", ""].map(PathBuf::from);
        assert_eq!(above(r"\\nas\art\photos"), on_share);
        assert_eq!(above(r"\\?\UNC\nas\art"), on_share[1..]);
        assert_eq!(above(r"C:\pics"), [r"C:\", ""].map(PathBuf::from));
        assert_eq!(above(r"\\?\C:\"), [drives()]);
        assert!(above("").is_empty());
    }

    #[test]
    fn a_name_leads_back_down_from_the_level_above() {
        for dir in [r"C:\pics", r"C:\", r"\\nas", r"\\nas\art", r"\\nas\art\a"] {
            let dir = Path::new(dir);
            assert_eq!(parent(dir).unwrap().join(entry_name(dir)), dir);
        }
        assert_eq!(entry_name(Path::new(r"\\?\C:\")), r"C:\");
    }

    #[test]
    fn only_a_server_itself_is_a_server() {
        assert_eq!(server(Path::new(r"\\nas")), Some("nas"));
        for other in ["", r"\\", r"\\nas\art", r"C:\nas", r"\\?\C:\"] {
            assert_eq!(server(Path::new(other)), None, "{other}");
        }
        assert_eq!(server_of(Path::new(r"\\nas\art\a")), Some(r"\\nas".into()));
        assert_eq!(server_of(Path::new(r"C:\nas")), None);
    }
}
