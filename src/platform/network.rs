//! The drives and network shares that Windows knows of.
//!
//! [`disk_shares`] asks a server and blocks until it answers or Windows gives
//! up on it. The others only ask Windows itself.

use std::{io, ptr, slice};

use windows::core::PCWSTR;
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, HANDLE, NO_ERROR};
use windows_sys::Win32::NetworkManagement::NetManagement::{
    MAX_PREFERRED_LENGTH, NetApiBufferFree,
};
use windows_sys::Win32::NetworkManagement::WNet::{
    NETRESOURCEW, RESOURCE_CONNECTED, RESOURCETYPE_ANY, RESOURCETYPE_PRINT, WNetCloseEnum,
    WNetEnumResourceW, WNetOpenEnumW,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetLogicalDrives, NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK,
};

/// A bit for every drive letter in use, with A in the lowest one.
pub fn drive_letters() -> u32 {
    // SAFETY: takes no arguments and only reads the letters.
    unsafe { GetLogicalDrives() }
}

/// What Windows is connected to on the network except printers, as
/// `\\server\share`. A server can be connected through `IPC$` alone, which
/// doesn't count as a disk.
pub fn connections() -> io::Result<Vec<String>> {
    struct Connections(HANDLE);

    impl Drop for Connections {
        fn drop(&mut self) {
            // SAFETY: opened below, and closed only here.
            unsafe { WNetCloseEnum(self.0) };
        }
    }

    let mut handle = ptr::null_mut();
    // SAFETY: this scope takes no resource to start from, and `handle` is
    // valid for the call to write to.
    check(unsafe {
        WNetOpenEnumW(
            RESOURCE_CONNECTED,
            RESOURCETYPE_ANY,
            0,
            ptr::null(),
            &mut handle,
        )
    })?;
    let connections = Connections(handle);

    // The 16 KB that Windows recommends, aligned for the pointers in it.
    let mut buffer = [0_usize; 16 * 1024 / size_of::<usize>()];
    let mut names = Vec::new();
    loop {
        let mut count = u32::MAX;
        let mut size = size_of_val(&buffer) as u32;
        // SAFETY: the handle is open, and `size` is the size of `buffer`.
        let status = unsafe {
            WNetEnumResourceW(
                connections.0,
                &mut count,
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            return Ok(names);
        }
        check(status)?;
        let found = buffer.as_ptr().cast::<NETRESOURCEW>();
        // SAFETY: on success the buffer starts with `count` of these.
        let found = unsafe { slice::from_raw_parts(found, count as usize) };
        let found = found
            .iter()
            .filter(|found| found.dwType != RESOURCETYPE_PRINT && !found.lpRemoteName.is_null());
        // SAFETY: a name that isn't null is a terminated string in `buffer`.
        names.extend(found.map(|found| unsafe { read_string(found.lpRemoteName) }));
    }
}

/// The names of the folders that `server` shares, administrative ones
/// included.
pub fn disk_shares(server: &str) -> io::Result<Vec<String>> {
    struct Shares(*mut u8);

    impl Drop for Shares {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: allocated by `NetShareEnum`, and freed only here.
                unsafe { NetApiBufferFree(self.0.cast()) };
            }
        }
    }

    let server: Vec<u16> = format!("\\\\{server}\0").encode_utf16().collect();
    let mut shares = Shares(ptr::null_mut());
    let (mut count, mut total) = (0, 0);
    // SAFETY: `server` is terminated, and the rest is valid for the call to
    // write to. Without a length limit it returns every share at once.
    check(unsafe {
        NetShareEnum(
            server.as_ptr(),
            1,
            &mut shares.0,
            MAX_PREFERRED_LENGTH,
            &mut count,
            &mut total,
            ptr::null_mut(),
        )
    })?;
    if shares.0.is_null() {
        return Ok(Vec::new());
    }
    // SAFETY: at level 1 the buffer starts with `count` of these.
    let found = unsafe { slice::from_raw_parts(shares.0.cast::<SHARE_INFO_1>(), count as usize) };
    let disks = found
        .iter()
        .filter(|share| share.shi1_type & STYPE_MASK == STYPE_DISKTREE);
    // SAFETY: every share has a terminated name in the buffer.
    Ok(disks
        .map(|share| unsafe { read_string(share.shi1_netname) })
        .collect())
}

/// # Safety
///
/// `string` must point to a string that ends with a zero.
unsafe fn read_string(string: *const u16) -> String {
    // SAFETY: the caller's promise.
    unsafe { PCWSTR(string).to_hstring() }.to_string_lossy()
}

fn check(status: u32) -> io::Result<()> {
    if status == NO_ERROR {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}
