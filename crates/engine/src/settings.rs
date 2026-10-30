use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use windows::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub spotlight_enabled: bool,
    pub clicks_enabled: bool,
    pub keystrokes_enabled: bool,
    pub show_shortcuts_only: bool,
    pub click_sound_enabled: bool,
    pub start_with_windows: bool,
    pub minimize_to_tray: bool,
    pub language: String,
    pub spot_diameter: f64,
    pub feather_size: f64,
    pub keystroke_font_size: f64,
    pub overlay_opacity: u8,
    pub overlay_color: String,
    pub left_click_color: String,
    pub right_click_color: String,
    pub spotlight_hotkey: String,
    pub clicks_hotkey: String,
    pub keystrokes_hotkey: String,
    pub increase_spot_size_hotkey: String,
    pub decrease_spot_size_hotkey: String,
    pub decrease_overlay_opacity_hotkey: String,
    pub increase_overlay_opacity_hotkey: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            spotlight_enabled: false,
            clicks_enabled: false,
            keystrokes_enabled: false,
            show_shortcuts_only: true,
            click_sound_enabled: false,
            start_with_windows: true,
            minimize_to_tray: true,
            language: "en".into(),
            spot_diameter: 660.,
            feather_size: 190.,
            keystroke_font_size: 40.,
            overlay_opacity: 166,
            overlay_color: "#000000".into(),
            left_click_color: "#35C2FF".into(),
            right_click_color: "#FF5C8A".into(),
            spotlight_hotkey: "Ctrl+Space".into(),
            clicks_hotkey: "Ctrl+Alt+C".into(),
            keystrokes_hotkey: "Ctrl+Alt+K".into(),
            increase_spot_size_hotkey: "Ctrl+Alt+Up".into(),
            decrease_spot_size_hotkey: "Ctrl+Alt+Down".into(),
            decrease_overlay_opacity_hotkey: "Ctrl+Alt+Left".into(),
            increase_overlay_opacity_hotkey: "Ctrl+Alt+Right".into(),
            extra: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn normalize(&mut self) {
        self.spot_diameter = self.spot_diameter.clamp(100., 800.);
        self.feather_size = self.feather_size.clamp(10., 220.);
        self.keystroke_font_size = self.keystroke_font_size.clamp(14., 48.);
        for (color, fallback) in [
            (&mut self.overlay_color, "#000000"),
            (&mut self.left_click_color, "#35C2FF"),
            (&mut self.right_click_color, "#FF5C8A"),
        ] {
            if rgb(color).is_none() {
                *color = fallback.into();
            }
        }
        for (hotkey, old, new) in [
            (
                &mut self.spotlight_hotkey,
                "Ctrl+Shift+F8",
                "Ctrl+Alt+Space",
            ),
            (&mut self.clicks_hotkey, "Ctrl+Shift+F9", "Ctrl+Alt+C"),
            (&mut self.keystrokes_hotkey, "Ctrl+Shift+F10", "Ctrl+Alt+K"),
        ] {
            if hotkey.eq_ignore_ascii_case(old) {
                *hotkey = new.into();
            }
        }
    }
}

pub fn rgb(text: &str) -> Option<[f32; 3]> {
    let text = text.strip_prefix('#')?;
    if text.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(text, 16).ok()?;
    Some([
        ((n >> 16) & 255) as f32 / 255.,
        ((n >> 8) & 255) as f32 / 255.,
        (n & 255) as f32 / 255.,
    ])
}

pub struct SettingsLock(HANDLE);
impl SettingsLock {
    pub fn acquire() -> Result<Self> {
        unsafe {
            let handle = CreateMutexW(None, false, w!("Local\\FocusPocus.Settings.v2"))?;
            let wait = WaitForSingleObject(handle, 5000);
            if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
                let _ = CloseHandle(handle);
                bail!("Timed out waiting for settings lock");
            }
            Ok(Self(handle))
        }
    }
}
impl Drop for SettingsLock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("FOCUSPOCUS_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA is unavailable"))
                .join("FocusPocus")
        })
}

pub fn load(path: &Path) -> Result<Settings> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    let mut settings: Settings = serde_json::from_slice(&fs::read(path)?)
        .context("Invalid settings.json; the existing file has been preserved")?;
    settings.normalize();
    Ok(settings)
}

// Merge only the fields this process actually changed, under the same named mutex
// as the WinUI process. Concurrent changes to unrelated controls are preserved.
pub fn save_changes(path: &Path, previous: &Settings, current: &Settings) -> Result<Settings> {
    let _lock = SettingsLock::acquire()?;
    let mut document = if path.exists() {
        serde_json::from_slice::<serde_json::Value>(&fs::read(path)?)?
    } else {
        serde_json::to_value(Settings::default())?
    };
    let old = serde_json::to_value(previous)?;
    let new = serde_json::to_value(current)?;
    let object = document
        .as_object_mut()
        .context("Settings must be a JSON object")?;
    for (key, value) in new.as_object().unwrap() {
        if old.get(key) != Some(value) {
            object.insert(key.clone(), value.clone());
        }
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, serde_json::to_vec_pretty(&document)?)?;
    // std::fs::rename replaces an existing destination atomically on Windows.
    fs::rename(&temporary, path)?;
    let mut merged: Settings = serde_json::from_value(document)?;
    merged.normalize();
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_json_and_unknown_properties_survive() {
        let mut s: Settings = serde_json::from_str(r##"{"SpotlightHotkey":"Ctrl+Shift+F8","SpotDiameter":900,"OverlayColor":"bad","FutureOption":42}"##).unwrap();
        s.normalize();
        assert_eq!(s.spotlight_hotkey, "Ctrl+Alt+Space");
        assert_eq!(s.spot_diameter, 800.);
        assert_eq!(s.overlay_color, "#000000");
        assert_eq!(serde_json::to_value(s).unwrap()["FutureOption"], 42);
    }
    #[test]
    fn concurrent_edits_merge_without_losing_unknown_fields() {
        let dir =
            std::env::temp_dir().join(format!("focuspocus-settings-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let original = Settings::default();
        let mut ui = original.clone();
        ui.spot_diameter = 300.;
        ui.extra.insert("Future".into(), true.into());
        fs::write(&path, serde_json::to_vec(&ui).unwrap()).unwrap();
        let mut engine = original.clone();
        engine.clicks_enabled = true;
        let saved = save_changes(&path, &original, &engine).unwrap();
        assert_eq!(saved.spot_diameter, 300.);
        assert!(saved.clicks_enabled);
        assert_eq!(saved.extra["Future"], true);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
