use anyhow::Result;
use std::{path::Path, thread};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::*, Storage::FileSystem::*, System::Threading::*,
        UI::WindowsAndMessaging::PostMessageW,
    },
};

pub struct Watcher {
    stop: HANDLE,
    thread: Option<thread::JoinHandle<()>>,
}
impl Watcher {
    pub fn start(directory: &Path, target: HWND) -> Result<Self> {
        let name: Vec<u16> = directory
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        unsafe {
            let change = FindFirstChangeNotificationW(
                PCWSTR(name.as_ptr()),
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
            )?;
            let stop = match CreateEventW(None, true, false, None) {
                Ok(h) => h,
                Err(e) => {
                    let _ = FindCloseChangeNotification(change);
                    return Err(e.into());
                }
            };
            // Pass integer handles across the thread boundary; this worker owns change,
            // and stop remains valid until the worker has joined.
            let (change_id, stop_id, target_id) =
                (change.0 as usize, stop.0 as usize, target.0 as usize);
            let worker = thread::spawn(move || {
                let change = HANDLE(change_id as _);
                let stop = HANDLE(stop_id as _);
                loop {
                    let wait = WaitForMultipleObjects(&[stop, change], false, INFINITE);
                    if wait != WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                        break;
                    }
                    if FindNextChangeNotification(change).is_err() {
                        break;
                    }
                    let _ = PostMessageW(
                        Some(HWND(target_id as _)),
                        crate::input::SETTINGS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
                let _ = FindCloseChangeNotification(change);
            });
            Ok(Self {
                stop,
                thread: Some(worker),
            })
        }
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop);
            if let Some(worker) = self.thread.take() {
                let _ = worker.join();
            }
            let _ = CloseHandle(self.stop);
        }
    }
}
