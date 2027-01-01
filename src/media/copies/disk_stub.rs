//! Stand-in for the saved gallery copies without the `disk-thumbs` feature.

use std::ffi::OsStr;
use std::path::Path;

use super::{Kind, Picture};
use crate::media::stamp::Stamp;

/// Never exists.
#[derive(Debug, Clone)]
pub enum DiskCopies {}

impl DiskCopies {
    pub fn new(_limit: u64) -> Option<Self> {
        None
    }

    pub fn set_limit(&self, _limit: u64) {
        match *self {}
    }

    pub fn tidy(&self) {
        match *self {}
    }

    pub fn load(&self, _: &Path, _: &OsStr, _: Stamp) -> Option<Picture> {
        match *self {}
    }

    pub fn facts(&self, _: &Path, _: &OsStr, _: Stamp) -> Option<((u32, u32), Kind)> {
        match *self {}
    }

    pub fn store(&self, _: &Path, _: &OsStr, _: Stamp, _: &Picture) -> bool {
        match *self {}
    }

    pub fn reconcile<'a>(&self, _: &Path, _: impl IntoIterator<Item = &'a OsStr>) {
        match *self {}
    }

    pub fn remove(&self, _container: &Path, _name: &OsStr) {
        match *self {}
    }
}

pub fn size_on_disk() -> u64 {
    0
}
