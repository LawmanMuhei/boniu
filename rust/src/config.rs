use crate::hotkey::{self, Bindings, Shortcut};
use std::{fs, io, path::{Path, PathBuf}};
use windows::{
    core::{Result, HSTRING},
    Data::Json::{JsonObject, JsonValue},
    Win32::Foundation::RECT,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub normal_bounds: Option<RECT>,
    pub live_bounds: Option<RECT>,
    pub mini_bounds: Option<RECT>,
    pub pinned: bool,
    pub muted: bool,
    pub immersive: bool,
    pub chrome_hidden: bool,
    pub mini: bool,
    pub tray: bool,
    pub auto_hide: bool,
    pub delay_ms: u32,
    pub edge_hide: bool,
    pub hide_inactive: bool,
    pub auto_landscape: bool,
    pub hide_left_nav: bool,
    pub hide_top_bar: bool,
    pub hide_right_bar: bool,
    pub shortcuts: Bindings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            normal_bounds: None,
            live_bounds: None,
            mini_bounds: None,
            pinned: true,
            muted: false,
            immersive: false,
            chrome_hidden: false,
            mini: false,
            tray: false,
            auto_hide: true,
            delay_ms: 100,
            edge_hide: false,
            hide_inactive: false,
            auto_landscape: false,
            hide_left_nav: false,
            hide_top_bar: false,
            hide_right_bar: false,
            shortcuts: hotkey::defaults(),
        }
    }
}

const SHORTCUT_NAMES: [&str; hotkey::COUNT] = [
    "HideShortcut", "ChromeShortcut", "MuteShortcut", "ImmersiveShortcut", "MiniShortcut",
];

fn read_bounds(json: &JsonObject, name: &str) -> Option<RECT> {
    let obj = json.GetNamedObject(&name.into()).ok()?;
    let integer = |name: &str| {
        let value = obj.GetNamedNumber(&name.into()).ok()?;
        (value.fract() == 0.0 && value.abs() <= 1_000_000.0).then_some(value as i32)
    };
    let left = integer("X")?;
    let top = integer("Y")?;
    let width = integer("Width")?;
    let height = integer("Height")?;
    (width > 0 && height > 0).then_some(RECT { left, top, right: left + width, bottom: top + height })
}

impl Config {
    pub fn directory() -> Option<PathBuf> {
        #[cfg(feature = "benchmark")]
        if let Some(dir) = crate::benchmark::directory() {
            return Some(dir.clone());
        }
        std::env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("BoniuNative"))
    }

    pub fn load(dir: &Path) -> Self {
        let path = dir.join("settings.json");
        if !fs::metadata(&path).is_ok_and(|file| file.len() <= 65536) { return Self::default(); }
        let Ok(text) = fs::read_to_string(path) else { return Self::default() };
        let Ok(json) = JsonObject::Parse(&HSTRING::from(text.trim_start_matches('\u{feff}'))) else {
            return Self::default();
        };
        let flag = |name: &str, default| json.GetNamedBoolean(&name.into()).unwrap_or(default);
        let mut shortcuts = hotkey::defaults();
        for (name, value) in SHORTCUT_NAMES.into_iter().zip(&mut shortcuts) {
            if let Ok(text) = json.GetNamedString(&name.into()) {
                let text = text.to_string();
                if text.trim().is_empty() { *value = None; }
                else if let Some(key) = Shortcut::parse(&text) { *value = Some(key); }
            }
        }
        let delay = json.GetNamedNumber(&"AutoHideDelayMilliseconds".into()).unwrap_or_default();
        let edge_hide = flag("EdgeAutoHideEnabled", false);
        // Keep the user's mouse-leave preference while edge hiding takes precedence.
        let auto_hide = if edge_hide { flag("AutoHideEnabledBeforeEdge", true) }
            else { flag("AutoHideEnabled", true) };
        Self {
            normal_bounds: read_bounds(&json, "NormalBounds"),
            live_bounds: read_bounds(&json, "LiveBounds"),
            mini_bounds: read_bounds(&json, "MiniBounds"),
            pinned: flag("AlwaysOnTop", true),
            muted: flag("Muted", false),
            immersive: flag("ImmersiveMode", false),
            chrome_hidden: flag("ChromeHidden", false),
            mini: flag("MiniMode", false),
            tray: flag("ShowTrayIcon", false),
            auto_hide,
            delay_ms: match delay { 300.0 => 300, 500.0 => 500, _ => 100 },
            edge_hide,
            hide_inactive: flag("HideWhenInactive", false),
            auto_landscape: flag("AutoLandscapeLive", false),
            hide_left_nav: flag("HideLeftNav", false),
            hide_top_bar: flag("HideTopBar", false),
            hide_right_bar: flag("HideRightBar", false),
            shortcuts,
        }
    }

    fn encode(&self) -> Result<String> {
        let json = JsonObject::new()?;
        for (name, rect) in [("NormalBounds", self.normal_bounds), ("LiveBounds", self.live_bounds), ("MiniBounds", self.mini_bounds)] {
            if let Some(r) = rect {
                let obj = JsonObject::new()?;
                for (key, value) in [("X", r.left), ("Y", r.top), ("Width", r.right - r.left), ("Height", r.bottom - r.top)] {
                    obj.SetNamedValue(&key.into(), &JsonValue::CreateNumberValue(value.into())?)?;
                }
                json.SetNamedValue(&name.into(), &obj)?;
            }
        }
        for (name, value) in [
            ("AlwaysOnTop", self.pinned), ("Muted", self.muted), ("ImmersiveMode", self.immersive),
            ("ChromeHidden", self.chrome_hidden), ("MiniMode", self.mini), ("ShowTrayIcon", self.tray),
            ("AutoHideEnabled", self.auto_hide && !self.edge_hide), ("AutoHideEnabledBeforeEdge", self.auto_hide),
            ("EdgeAutoHideEnabled", self.edge_hide), ("HideWhenInactive", self.hide_inactive),
            ("AutoLandscapeLive", self.auto_landscape), ("HideLeftNav", self.hide_left_nav),
            ("HideTopBar", self.hide_top_bar), ("HideRightBar", self.hide_right_bar),
        ] {
            json.SetNamedValue(&name.into(), &JsonValue::CreateBooleanValue(value)?)?;
        }
        json.SetNamedValue(&"AutoHideDelayMilliseconds".into(), &JsonValue::CreateNumberValue(self.delay_ms.into())?)?;
        for (name, shortcut) in SHORTCUT_NAMES.into_iter().zip(self.shortcuts) {
            let text = shortcut.map(|key| key.to_string()).unwrap_or_default();
            json.SetNamedValue(&name.into(), &JsonValue::CreateStringValue(&text.into())?)?;
        }
        Ok(json.Stringify()?.to_string())
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let text = self.encode().map_err(io::Error::other)?;
        fs::create_dir_all(dir)?;
        let temp = dir.join(format!("settings.{}.tmp", std::process::id()));
        let written = fs::write(&temp, text).and_then(|_| fs::rename(&temp, dir.join("settings.json")));
        if written.is_err() { let _ = fs::remove_file(temp); }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

    #[test]
    fn settings_round_trip_and_corrupt_input() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() };
        let dir = std::env::temp_dir().join(format!("boniu-settings-{}", std::process::id()));
        let mut config = Config {
            mini: true, edge_hide: true, muted: true, delay_ms: 500, auto_landscape: true,
            normal_bounds: Some(RECT { left: -530, top: 16, right: -30, bottom: 760 }),
            ..Default::default()
        };
        config.shortcuts[0] = None;
        config.shortcuts[4] = Shortcut::parse("Control+Shift+F9");
        config.save(&dir).unwrap();
        assert_eq!(Config::load(&dir), config);
        config.auto_hide = false;
        config.save(&dir).unwrap();
        assert_eq!(Config::load(&dir), config);
        let path = dir.join("settings.json");
        fs::write(&path, r#"{"Muted":true,"AutoHideDelayMilliseconds":123,"HideShortcut":"Ctrl+Alt+Delete","MiniBounds":{"X":1e50}}"#).unwrap();
        assert_eq!(Config::load(&dir), Config { muted: true, ..Default::default() });
        fs::write(&path, "{").unwrap();
        assert_eq!(Config::load(&dir), Config::default());
        fs::remove_file(path).unwrap();
        fs::remove_dir(&dir).unwrap();
        unsafe { RoUninitialize() };
    }
}
