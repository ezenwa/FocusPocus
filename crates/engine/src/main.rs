#![windows_subsystem = "windows"]

mod hotkeys;
mod input;
mod platform;
mod render;
mod settings;
mod watcher;

use anyhow::{Context, Result};
use render::{KeyBadge, Pulse, Renderer, Scene};
use settings::Settings;
use std::{cell::RefCell, fs, path::PathBuf, sync::atomic::Ordering, time::Instant};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        Media::Audio::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

const FRAME: usize = 1;
const SAVE: usize = 2;
const KEY_EXPIRY: usize = 3;
const SELF_TEST: usize = 4;
thread_local! { static APP: RefCell<Option<App>> = const { RefCell::new(None) }; }

pub fn log_error(message: &str) {
    // Do not record input events or key labels.
    use std::io::Write;
    let directory = settings::data_dir();
    let _ = fs::create_dir_all(&directory);
    if let Ok(mut file) = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(directory.join("native-engine.log"))
    {
        let _ = writeln!(
            file,
            "{} {message}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        );
    }
}

struct App {
    hwnd: HWND,
    overlay: HWND,
    settings: Settings,
    baseline: Settings,
    path: PathBuf,
    renderer: Option<Renderer>,
    scene: Scene,
    privacy: platform::Privacy,
    tray: Option<platform::Tray>,
    _hooks: input::InputThread,
    _watcher: watcher::Watcher,
    pending_save: bool,
    frame_scheduled: bool,
    topmost: bool,
    no_startup: bool,
    self_test: Option<PathBuf>,
    test_step: u32,
    started: Instant,
    errors: u32,
    settings_stamp: Option<(std::time::SystemTime, u64)>,
    test_click_through: bool,
    test_idle_frames: u64,
}

fn settings_stamp(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    let metadata = fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

impl App {
    unsafe fn new(hwnd: HWND, overlay: HWND, self_test: Option<PathBuf>) -> Result<Self> {
        let directory = settings::data_dir();
        fs::create_dir_all(&directory)?;
        let path = directory.join("settings.json");
        let settings = settings::load(&path).unwrap_or_else(|e| {
            log_error(&e.to_string());
            Settings::default()
        });
        let hooks = input::InputThread::start(hwnd)?;
        let watcher = watcher::Watcher::start(&directory, hwnd)?;
        let test = self_test.is_some();
        let tray = if test {
            None
        } else {
            Some(platform::Tray::new(hwnd)?)
        };
        let no_startup = test || std::env::args().any(|a| a == "--no-startup");
        let settings_stamp = settings_stamp(&path);
        let mut app = Self {
            hwnd,
            overlay,
            baseline: settings.clone(),
            settings,
            path,
            renderer: None,
            scene: Scene::new(),
            privacy: platform::Privacy::new(),
            tray,
            _hooks: hooks,
            _watcher: watcher,
            pending_save: false,
            frame_scheduled: false,
            topmost: !platform::settings_foreground(),
            no_startup,
            self_test,
            test_step: 0,
            started: Instant::now(),
            errors: 0,
            settings_stamp,
            test_click_through: false,
            test_idle_frames: 0,
        };
        if !no_startup {
            if let Err(e) = platform::set_startup(app.settings.start_with_windows) {
                log_error(&e.to_string());
            }
        }
        let _ = GetCursorPos(&mut app.scene.cursor);
        app.apply();
        if test {
            SetTimer(
                Some(hwnd),
                SELF_TEST,
                std::env::var("FOCUSPOCUS_SELF_TEST_INTERVAL_MS")
                    .ok()
                    .and_then(|n| n.parse::<u32>().ok())
                    .unwrap_or(350)
                    .clamp(100, 5000),
                None,
            );
        }
        Ok(app)
    }

    unsafe fn schedule_frame(&mut self) {
        if !self.frame_scheduled {
            SetTimer(Some(self.hwnd), FRAME, 16, None);
            self.frame_scheduled = true;
        }
    }

    unsafe fn apply(&mut self) {
        input::TRACK_POINTER.store(self.settings.spotlight_enabled, Ordering::Relaxed);
        if !self.settings.clicks_enabled {
            self.scene.pulses.clear();
        }
        if !self.settings.keystrokes_enabled {
            self.scene.key = None;
        }
        if self.scene.visible(&self.settings) {
            self.schedule_frame();
        } else {
            let _ = ShowWindow(self.overlay, SW_HIDE);
            let _ = KillTimer(Some(self.hwnd), FRAME);
            self.frame_scheduled = false;
        }
    }

    unsafe fn frame(&mut self) -> Result<()> {
        let _ = KillTimer(Some(self.hwnd), FRAME);
        self.frame_scheduled = false;
        self.scene.prune();
        if !self.scene.visible(&self.settings) {
            let _ = ShowWindow(self.overlay, SW_HIDE);
            return Ok(());
        }
        if self.settings.spotlight_enabled {
            let _ = GetCursorPos(&mut self.scene.cursor);
        }
        if self.renderer.is_none() {
            self.renderer = Some(Renderer::new(self.overlay)?);
        }
        if let Err(error) =
            self.renderer
                .as_mut()
                .unwrap()
                .render(&self.settings, &self.scene, self.topmost)
        {
            // Recreate resources after device loss, display changes, or GPU reset.
            self.renderer = None;
            self.errors += 1;
            if self.errors < 4 {
                self.schedule_frame();
            }
            return Err(error);
        }
        if self.scene.animating(&self.settings) {
            self.schedule_frame();
        }
        Ok(())
    }

    unsafe fn changed(&mut self) {
        self.pending_save = true;
        SetTimer(Some(self.hwnd), SAVE, 150, None);
        self.apply();
    }

    unsafe fn flush(&mut self) -> Result<()> {
        let _ = KillTimer(Some(self.hwnd), SAVE);
        if self.pending_save {
            let merged = settings::save_changes(&self.path, &self.baseline, &self.settings)?;
            self.settings = merged.clone();
            self.baseline = merged;
            self.pending_save = false;
            self.settings_stamp = settings_stamp(&self.path);
            self.apply();
        }
        Ok(())
    }

    unsafe fn reload(&mut self) -> Result<()> {
        let stamp = settings_stamp(&self.path);
        if stamp == self.settings_stamp {
            return Ok(());
        }
        if self.pending_save {
            self.flush()?;
        }
        self.settings_stamp = stamp;
        let settings = settings::load(&self.path)?;
        if settings == self.settings {
            return Ok(());
        }
        if settings.spotlight_enabled && !self.settings.spotlight_enabled {
            self.scene.spotlight_since = Instant::now();
        }
        if !self.no_startup && settings.start_with_windows != self.settings.start_with_windows {
            platform::set_startup(settings.start_with_windows)?;
        }
        self.settings = settings.clone();
        self.baseline = settings;
        self.apply();
        Ok(())
    }

    unsafe fn action(&mut self, index: usize) {
        match index {
            0 => {
                self.settings.spotlight_enabled = !self.settings.spotlight_enabled;
                self.scene.spotlight_since = Instant::now();
                let _ = GetCursorPos(&mut self.scene.cursor);
            }
            1 => self.settings.clicks_enabled = !self.settings.clicks_enabled,
            2 => self.settings.keystrokes_enabled = !self.settings.keystrokes_enabled,
            3 => self.settings.spot_diameter = (self.settings.spot_diameter + 70.).min(800.),
            4 => self.settings.spot_diameter = (self.settings.spot_diameter - 70.).max(100.),
            5 => self.settings.overlay_opacity = self.settings.overlay_opacity.saturating_sub(26),
            6 => self.settings.overlay_opacity = self.settings.overlay_opacity.saturating_add(26),
            _ => return,
        }
        self.changed();
    }

    unsafe fn key(&mut self, vk: u32, mods: u32, repeat: bool) {
        let keys = [
            &self.settings.spotlight_hotkey,
            &self.settings.clicks_hotkey,
            &self.settings.keystrokes_hotkey,
            &self.settings.increase_spot_size_hotkey,
            &self.settings.decrease_spot_size_hotkey,
            &self.settings.decrease_overlay_opacity_hotkey,
            &self.settings.increase_overlay_opacity_hotkey,
        ];
        if let Some(index) = keys
            .iter()
            .position(|k| hotkeys::parse(k) == Some((mods, vk)))
        {
            if !repeat || index >= 3 {
                self.action(index);
            }
            return;
        }
        if self.settings.keystrokes_enabled
            && (!self.settings.show_shortcuts_only || mods != 0)
            && !self.privacy.password_focused()
        {
            if !self.settings.spotlight_enabled {
                let _ = GetCursorPos(&mut self.scene.cursor);
            }
            self.scene.key = Some(KeyBadge {
                text: hotkeys::format(mods, vk),
                start: Instant::now(),
            });
            SetTimer(Some(self.hwnd), KEY_EXPIRY, 1400, None);
            self.schedule_frame();
        }
    }

    unsafe fn click(&mut self, left: bool, x: i32, y: i32) {
        if !self.settings.clicks_enabled {
            return;
        }
        if self.scene.pulses.len() >= 8 {
            self.scene.pulses.remove(0);
        }
        if !self.settings.spotlight_enabled {
            self.scene.cursor = POINT { x, y };
        }
        self.scene.pulses.push(Pulse {
            point: POINT { x, y },
            color: if left {
                self.settings.left_click_color.clone()
            } else {
                self.settings.right_click_color.clone()
            },
            start: Instant::now(),
            compact: !self.settings.spotlight_enabled,
        });
        if self.settings.click_sound_enabled {
            let _ = PlaySoundW(
                w!("SystemAsterisk"),
                None,
                SND_ALIAS | SND_ASYNC | SND_NODEFAULT,
            );
        }
        self.schedule_frame();
    }

    unsafe fn foreground(&mut self) {
        self.topmost = !platform::settings_foreground();
        let _ = SetWindowPos(
            self.overlay,
            Some(if self.topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            }),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }

    unsafe fn test_tick(&mut self) -> Result<()> {
        self.test_step += 1;
        match self.test_step {
            1 => {
                self.settings.spotlight_enabled = true;
                self.scene.spotlight_since = Instant::now();
                self.apply();
            }
            2 => {
                self.test_click_through = WindowFromPoint(self.scene.cursor) != self.overlay;
                self.settings.clicks_enabled = true;
                self.click(true, self.scene.cursor.x, self.scene.cursor.y);
            }
            3 => {
                self.settings.keystrokes_enabled = true;
                self.scene.key = Some(KeyBadge {
                    text: "Ctrl+Alt+K".into(),
                    start: Instant::now(),
                });
                self.schedule_frame();
            }
            4 => {
                self.settings.spotlight_enabled = false;
                self.scene.key = None;
                self.click(false, self.scene.cursor.x, self.scene.cursor.y);
                self.apply();
            }
            5 => {
                self.scene.key = Some(KeyBadge {
                    text: "Ctrl+Space".into(),
                    start: Instant::now(),
                });
                self.schedule_frame();
            }
            6 => {
                self.scene.key = None;
                self.apply();
                self.test_idle_frames = self.renderer.as_ref().map_or(0, |r| r.frames);
            }
            8 => {
                let frames = self.renderer.as_ref().map_or(0, |r| r.frames);
                let report = serde_json::json!({"engine":"rust","hooks_installed":true,"frames":frames,"render_errors":self.errors,"software_renderer":self.renderer.as_ref().is_some_and(|r|r.software),"idle_frame_timer":self.frame_scheduled,"idle_frames_unchanged":frames==self.test_idle_frames,"click_through":self.test_click_through,"elapsed_ms":self.started.elapsed().as_millis(),"pid":std::process::id()});
                fs::write(
                    self.self_test.as_ref().unwrap(),
                    serde_json::to_vec_pretty(&report)?,
                )?;
                let _ = DestroyWindow(self.hwnd);
            }
            _ => (),
        }
        Ok(())
    }

    unsafe fn message(&mut self, message: u32, wp: WPARAM, lp: LPARAM) -> Result<()> {
        if let Some(tray) = &self.tray {
            tray.explorer_restarted(message);
        }
        match message {
            input::POINTER => {
                input::acknowledge_pointer();
                if self.settings.spotlight_enabled {
                    self.schedule_frame();
                }
            }
            input::LEFT_CLICK | input::RIGHT_CLICK => {
                self.click(message == input::LEFT_CLICK, wp.0 as i32, lp.0 as i32)
            }
            input::KEY => self.key((wp.0 & 0xFFFF) as u32, lp.0 as u32, wp.0 & 0x10000 != 0),
            input::FOREGROUND => self.foreground(),
            input::SETTINGS => self.reload()?,
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                self.renderer = None;
                self.apply();
            }
            WM_TIMER => match wp.0 {
                FRAME => self.frame()?,
                SAVE => self.flush()?,
                KEY_EXPIRY => {
                    let _ = KillTimer(Some(self.hwnd), KEY_EXPIRY);
                    self.scene.key = None;
                    self.schedule_frame();
                }
                SELF_TEST => self.test_tick()?,
                _ => (),
            },
            platform::TRAY_MESSAGE => {
                if lp.0 as u32 == WM_LBUTTONDBLCLK {
                    platform::launch_settings()?;
                }
                if matches!(lp.0 as u32, WM_RBUTTONUP | WM_CONTEXTMENU) {
                    match self.tray.as_ref().map_or(0, |t| t.menu(&self.settings)) {
                        1 => platform::launch_settings()?,
                        2 => self.action(0),
                        3 => self.action(1),
                        4 => self.action(2),
                        5 => {
                            self.flush()?;
                            let _ = DestroyWindow(self.hwnd);
                        }
                        _ => (),
                    }
                }
            }
            WM_CLOSE => {
                self.flush()?;
                let _ = DestroyWindow(self.hwnd);
            }
            _ => (),
        }
        Ok(())
    }
}

unsafe extern "system" fn controller(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if message == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    APP.with(|app| {
        if let Ok(mut cell) = app.try_borrow_mut() {
            if let Some(app) = cell.as_mut() {
                if let Err(error) = app.message(message, wp, lp) {
                    log_error(&format!("{error:#}"));
                }
            }
        }
    });
    if message == WM_CLOSE {
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, message, wp, lp)
}

unsafe extern "system" fn overlay(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, message, wp, lp),
    }
}

fn run() -> Result<()> {
    unsafe {
        let args: Vec<String> = std::env::args().collect();
        let test = args
            .iter()
            .position(|a| a == "--self-test")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from);
        if let Some(report) = &test {
            let dir = report.with_extension("data");
            fs::create_dir_all(&dir)?;
            std::env::set_var("FOCUSPOCUS_DATA_DIR", dir);
        }
        let Some(_instance) = platform::SingleInstance::acquire(test.is_some())? else {
            return Ok(());
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let instance = GetModuleHandleW(None)?;
        let class = if test.is_some() {
            w!("FocusPocus.Native.SelfTest")
        } else {
            w!("FocusPocus.Native.Controller")
        };
        for (name, procedure) in [
            (
                class,
                Some(controller as unsafe extern "system" fn(_, _, _, _) -> _),
            ),
            (
                w!("FocusPocus.Native.Overlay"),
                Some(overlay as unsafe extern "system" fn(_, _, _, _) -> _),
            ),
        ] {
            let wc = WNDCLASSW {
                lpfnWndProc: procedure,
                hInstance: instance.into(),
                lpszClassName: name,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("FocusPocus Engine"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let overlay = CreateWindowExW(
            WS_EX_LAYERED
                | WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TRANSPARENT
                | WS_EX_NOACTIVATE
                | if test.is_some() {
                    WS_EX_APPWINDOW
                } else {
                    WS_EX_TOOLWINDOW
                },
            w!("FocusPocus.Native.Overlay"),
            w!("FocusPocus Overlay"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SetLayeredWindowAttributes(overlay, COLORREF(0), 255, LWA_ALPHA)?;
        APP.with(|a| -> Result<()> {
            *a.borrow_mut() = Some(App::new(hwnd, overlay, test)?);
            Ok(())
        })?;
        let mut msg = MSG::default();
        loop {
            let result = GetMessageW(&mut msg, None, 0, 0).0;
            if result == -1 {
                return Err(windows::core::Error::from_thread().into());
            }
            if result == 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|a| {
            a.borrow_mut().take();
        });
        let _ = DestroyWindow(overlay);
        CoUninitialize();
        Ok(())
    }
}

fn main() {
    if let Err(error) = run().context("FocusPocus native engine failed") {
        log_error(&format!("{error:#}"));
        if !std::env::args().any(|a| a == "--self-test") {
            let message = platform::wide(&format!("FocusPocus could not start.\n\n{error:#}"));
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(message.as_ptr()),
                    w!("FocusPocus"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
        std::process::exit(1);
    }
}
