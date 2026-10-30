use anyhow::{bail, Result};
use std::{os::windows::process::CommandExt, path::Path, process::Command};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, Registry::*, Threading::*},
        UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*},
    },
};

pub const TRAY_MESSAGE: u32 = WM_APP + 20;
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub struct SingleInstance(HANDLE);
impl SingleInstance {
    pub fn acquire(test: bool) -> Result<Option<Self>> {
        unsafe {
            let name = if test {
                format!("Local\\FocusPocus.Engine.Test.{}", std::process::id())
            } else {
                "Local\\FocusPocus.Engine.Singleton".into()
            };
            let name = wide(&name);
            let h = CreateMutexW(None, false, PCWSTR(name.as_ptr()))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(h);
                return Ok(None);
            }
            Ok(Some(Self(h)))
        }
    }
}
impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn set_startup(enabled: bool) -> Result<()> {
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .ok()?;
        let result = if enabled {
            let exe = std::env::current_exe()?;
            let value = wide(&format!("\"{}\" --tray", exe.display()));
            let bytes = std::slice::from_raw_parts(value.as_ptr() as *const u8, value.len() * 2);
            RegSetValueExW(key, w!("FocusPocus"), Some(0), REG_SZ, Some(bytes))
        } else {
            let result = RegDeleteValueW(key, w!("FocusPocus"));
            if result == ERROR_FILE_NOT_FOUND {
                ERROR_SUCCESS
            } else {
                result
            }
        };
        let _ = RegCloseKey(key);
        result.ok()?;
        Ok(())
    }
}

pub fn launch_settings() -> Result<()> {
    let exe = std::env::current_exe()?.with_file_name("FocusPocus.exe");
    if !exe.exists() {
        bail!("FocusPocus.exe was not found alongside the engine");
    }
    Command::new(exe).creation_flags(0x08000000).spawn()?;
    Ok(())
}

pub fn settings_foreground() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut path = [0u16; 32768];
        let mut size = path.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(path.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(process);
        ok && Path::new(&String::from_utf16_lossy(&path[..size as usize]))
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("FocusPocus.exe"))
    }
}

pub struct Privacy {
    automation: Option<IUIAutomation>,
}
impl Privacy {
    pub fn new() -> Self {
        Self { automation: None }
    }
    // Fail closed when the focused control cannot be inspected. UI Automation
    // covers modern password controls in addition to classic ES_PASSWORD edits.
    pub unsafe fn password_focused(&mut self) -> bool {
        let foreground = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(foreground, None);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(thread, &mut info).is_ok()
            && !info.hwndFocus.is_invalid()
            && GetWindowLongPtrW(info.hwndFocus, GWL_STYLE) & 0x20 != 0
        {
            return true;
        }
        if self.automation.is_none() {
            self.automation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        }
        self.automation
            .as_ref()
            .and_then(|a| a.GetFocusedElement().ok())
            .and_then(|e| e.CurrentIsPassword().ok())
            .is_none_or(|v| v.as_bool())
    }
}

pub struct Tray {
    data: NOTIFYICONDATAW,
    taskbar_created: u32,
}
impl Tray {
    pub unsafe fn new(hwnd: HWND) -> Result<Self> {
        let module = GetModuleHandleW(None)?;
        // MAKEINTRESOURCEW(1): an integer resource id, never a dereferenced pointer.
        let resource = PCWSTR(std::ptr::without_provenance(1));
        let icon = LoadIconW(Some(module.into()), resource)
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))?;
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            uCallbackMessage: TRAY_MESSAGE,
            hIcon: icon,
            ..Default::default()
        };
        let tip = wide("FocusPocus");
        data.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(NIM_ADD, &data).ok()?;
        Ok(Self {
            data,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        })
    }
    pub unsafe fn explorer_restarted(&self, message: u32) {
        if message == self.taskbar_created {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.data);
        }
    }
    pub unsafe fn menu(&self, settings: &crate::settings::Settings) -> u32 {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let es = settings.language == "es";
        for (id, en, spanish, checked) in [
            (1, "Show FocusPocus", "Mostrar FocusPocus", false),
            (
                2,
                "Toggle spotlight",
                "Alternar foco",
                settings.spotlight_enabled,
            ),
            (
                3,
                "Toggle clicks",
                "Alternar clics",
                settings.clicks_enabled,
            ),
            (
                4,
                "Toggle keystrokes",
                "Alternar teclas",
                settings.keystrokes_enabled,
            ),
            (5, "Exit", "Salir", false),
        ] {
            if id == 2 || id == 5 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            }
            let text = wide(if es { spanish } else { en });
            let _ = AppendMenuW(
                menu,
                MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED },
                id,
                PCWSTR(text.as_ptr()),
            );
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(self.data.hWnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            p.x,
            p.y,
            Some(0),
            self.data.hWnd,
            None,
        )
        .0 as u32;
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(self.data.hWnd), WM_NULL, WPARAM(0), LPARAM(0));
        selected
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
        }
    }
}
