//! Comparing paths by their text, so a drive that is gone can't hold it up.

use std::path::{Component, Path, PathBuf};

/// `path` from the root with no `..`, so that its parents are the folders
/// above it.
pub fn absolute(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    let mut clean = PathBuf::new();
    for component in path.components() {
        if component == Component::ParentDir {
            clean.pop();
        } else {
            clean.push(component);
        }
    }
    Some(clean)
}

/// What `path` has in common with every path or name that is the same to the
/// platform. Windows ignores case, and a path from the command line can differ
/// in it from a listing.
pub fn comparable(path: &Path) -> PathBuf {
    if cfg!(windows) {
        path.to_string_lossy().to_lowercase().into()
    } else {
        path.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_followed_up_from_the_root() {
        let path = absolute(Path::new("a/../b/c.png")).unwrap();
        assert!(path.is_absolute());
        let here = std::env::current_dir().unwrap();
        assert_eq!(path.parent().and_then(Path::parent), Some(here.as_path()));
    }

    #[test]
    fn case_only_matters_where_the_platform_says_so() {
        let same = |a: &str, b: &str| comparable(Path::new(a)) == comparable(Path::new(b));
        assert!(same("Pics", "Pics"));
        assert_eq!(same("Pics", "pics"), cfg!(windows));
        assert!(!same("Pics", "Pic"));
    }
}
