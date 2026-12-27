//! Lets a relaunched process wait for the one it replaces to exit, by handing
//! it a handle on that process.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};

use windows_sys::Win32::Foundation::DuplicateHandle;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, INFINITE, PROCESS_SYNCHRONIZE, TerminateProcess, WaitForSingleObject,
};

/// A handle on this process that child processes inherit under the same value.
/// Unlike a process id, it can't end up meaning another process.
pub fn own_process() -> std::io::Result<OwnedHandle> {
    let mut handle = std::ptr::null_mut();
    // SAFETY: the source is this process's pseudo handle, `handle` is a valid
    // place for the result, and the new handle is owned only by the return value.
    unsafe {
        let this = GetCurrentProcess();
        if DuplicateHandle(this, this, this, &mut handle, PROCESS_SYNCHRONIZE, 1, 0) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(handle))
    }
}

/// The value to pass to the child.
pub fn to_value(process: &OwnedHandle) -> String {
    (process.as_raw_handle() as usize).to_string()
}

/// Block until the process behind an inherited handle has exited, which also
/// means Windows has closed everything it had open. Returns at once if `value`
/// isn't a handle.
pub fn wait_for_exit(value: &str) {
    let Ok(handle) = value.parse::<usize>() else {
        return;
    };
    // SAFETY: Windows checks the handle and fails the wait if it isn't one.
    unsafe { WaitForSingleObject(handle as RawHandle, INFINITE) };
}

/// End this process without telling its libraries. The graphics driver that just
/// failed is one of them, and if it hung here the new process would wait on it.
pub fn exit_now() -> ! {
    // SAFETY: ends only this process, and there is nothing left to save.
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    // Only reached if Windows refused.
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_ends_when_the_process_exits() {
        // `sort` runs until its input closes.
        let mut child = std::process::Command::new("sort")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let value = (child.as_raw_handle() as usize).to_string();
        let (returned, early) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            wait_for_exit(&value);
            let _ = returned.send(());
        });
        let quiet = std::time::Duration::from_millis(100);
        assert!(early.recv_timeout(quiet).is_err(), "it is still running");
        drop(child.stdin.take());
        waiter.join().unwrap();
        assert!(child.try_wait().unwrap().is_some());
    }

    #[test]
    fn a_value_that_is_no_handle_is_not_waited_for() {
        wait_for_exit("");
        wait_for_exit("1");
    }

    #[test]
    fn a_child_inherits_the_handle() {
        use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT};
        let process = own_process().unwrap();
        let mut flags = 0;
        // SAFETY: the handle is open and `flags` is a valid place for the result.
        assert_ne!(
            unsafe { GetHandleInformation(process.as_raw_handle(), &mut flags) },
            0
        );
        assert_eq!(flags & HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    }
}
