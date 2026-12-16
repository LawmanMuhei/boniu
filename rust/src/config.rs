use crate::hotkey::{self, Bindings, Shortcut};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    core::{Result, HSTRING},
    Data::Json::{JsonObject, JsonValue},
    Win32::Foundation::RECT,
};

pub const MIN_DELAY_MS: u32 = 50;
pub const MAX_DELAY_MS: u32 = 3000;
pub const DELAY_STEP_MS: u32 = 50;
const SETTINGS: &str = "settings.json";
pub(crate) const LAST_GOOD: &str = "settings.last-good.json";
const MAX_BYTES: u64 = 65536;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub normal_bounds: Option<RECT>,
    pub live_bounds: Option<RECT>,
    pub mini_bounds: Option<RECT>,
    pub normal_dpi: u32,
    pub live_dpi: u32,
    pub mini_dpi: u32,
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
            normal_dpi: 0,
            live_dpi: 0,
            mini_dpi: 0,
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

fn read_text(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    fs::File::open(path)?.take(MAX_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(text)
}

fn parse(text: &str) -> io::Result<JsonObject> {
    let mut json = None;
    let input = HSTRING::from(text.trim_start_matches('\u{feff}'));
    if !JsonObject::TryParse(&input, &mut json).map_err(io::Error::other)? {
        return Err(io::ErrorKind::InvalidData.into());
    }
    json.ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn read_settings(path: &Path) -> io::Result<(String, JsonObject)> {
    let text = read_text(path)?;
    let json = parse(&text)?;
    Ok((text, json))
}

fn upgrade_backup(dir: &Path) -> Option<(String, JsonObject)> {
    let mut files: Vec<_> = fs::read_dir(dir.join("Backups")).ok()?.flatten().filter_map(|file| {
        let name = file.file_name();
        let token = name.to_str()?.strip_prefix("settings-before-update-")?.strip_suffix(".json")?;
        if token.len() != 32 || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !file.file_type().ok()?.is_file() {
            return None;
        }
        Some((file.metadata().ok()?.modified().ok()?, file.path()))
    }).collect();
    files.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
    files.into_iter().find_map(|(_, path)| read_settings(&path).ok())
}

fn write_settings(path: &Path, text: &str) -> io::Result<()> {
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let written = fs::write(&temp, text).and_then(|_| fs::rename(&temp, path));
    if written.is_err() { let _ = fs::remove_file(temp); }
    written
}

impl Config {
    pub fn directory() -> Option<PathBuf> {
        #[cfg(feature = "benchmark")]
        if let Some(dir) = crate::benchmark::directory() {
            return Some(dir.clone());
        }
        std::env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("BoniuNative"))
    }

    pub fn load_with_recovery(dir: &Path) -> (Self, &'static str, bool) {
        use io::ErrorKind::{InvalidData, NotFound};
        let path = dir.join(SETTINGS);
        let failure = match read_settings(&path) {
            Ok((_, json)) => return (Self::decode(&json), "", true),
            Err(error) => error.kind(),
        };
        let backup = read_settings(&dir.join(LAST_GOOD));
        let both_missing = failure == NotFound && backup.as_ref().is_err_and(|error| error.kind() == NotFound);

        // Never overwrite a temporarily inaccessible file with defaults on the next window move.
        if !matches!(failure, NotFound | InvalidData)
            || backup.as_ref().is_err_and(|error| !matches!(error.kind(), NotFound | InvalidData)) {
            let config = backup.map(|(_, json)| Self::decode(&json)).unwrap_or_default();
            return (config, "设置暂时无法读取，本次暂停保存", false);
        }
        // A previous recovery may have moved a damaged file aside before the write failed.
        let recovered = backup.ok().or_else(|| upgrade_backup(dir));
        if both_missing && recovered.is_none() {
            return (Self::default(), "", true);
        }
        let config = recovered.as_ref().map(|(_, json)| Self::decode(json)).unwrap_or_default();
        if failure == InvalidData {
            let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
            let damaged = dir.join(format!("settings.damaged-{timestamp}.json"));
            if fs::rename(&path, damaged).is_err() {
                return (config, "无法留存损坏的设置，本次暂停保存", false);
            }
        }
        if let Some((text, _)) = recovered {
            if write_settings(&path, &text).is_err() {
                return (config, "已读取备份，无法写回设置", false);
            }
            return (config, "已从备份恢复设置", true);
        }
        (config, "设置文件损坏，已使用默认设置", true)
    }

    fn decode(json: &JsonObject) -> Self {
        let flag = |name: &str, default| json.GetNamedBoolean(&name.into()).unwrap_or(default);
        let dpi = |name: &str| {
            let value = json.GetNamedNumber(&name.into()).unwrap_or_default();
            if value.fract() == 0.0 && (48.0..=960.0).contains(&value) { value as u32 } else { 0 }
        };
        let mut shortcuts = hotkey::defaults();
        for (name, value) in SHORTCUT_NAMES.into_iter().zip(&mut shortcuts) {
            if let Ok(text) = json.GetNamedString(&name.into()) {
                let text = text.to_string();
                if text.trim().is_empty() { *value = None; }
                else if let Some(key) = Shortcut::parse(&text) { *value = Some(key); }
            }
        }
        let delay = json.GetNamedNumber(&"AutoHideDelayMilliseconds".into()).unwrap_or_default();
        let delay_ms = if (f64::from(MIN_DELAY_MS)..=f64::from(MAX_DELAY_MS)).contains(&delay)
            && delay % f64::from(DELAY_STEP_MS) == 0.0 {
            delay as u32
        } else { 100 };
        let edge_hide = flag("EdgeAutoHideEnabled", false);
        // Keep the user's mouse-leave preference while edge hiding takes precedence.
        let auto_hide = if edge_hide { flag("AutoHideEnabledBeforeEdge", true) }
            else { flag("AutoHideEnabled", true) };
        Self {
            normal_bounds: read_bounds(json, "NormalBounds"),
            live_bounds: read_bounds(json, "LiveBounds"),
            mini_bounds: read_bounds(json, "MiniBounds"),
            normal_dpi: dpi("NormalDpi"),
            live_dpi: dpi("LiveDpi"),
            mini_dpi: dpi("MiniDpi"),
            pinned: flag("AlwaysOnTop", true),
            muted: flag("Muted", false),
            immersive: flag("ImmersiveMode", false),
            chrome_hidden: flag("ChromeHidden", false),
            mini: flag("MiniMode", false),
            tray: flag("ShowTrayIcon", false),
            auto_hide,
            delay_ms,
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
        for (name, dpi) in [("NormalDpi", self.normal_dpi), ("LiveDpi", self.live_dpi), ("MiniDpi", self.mini_dpi)] {
            if (48..=960).contains(&dpi) {
                json.SetNamedValue(&name.into(), &JsonValue::CreateNumberValue(dpi.into())?)?;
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
        // Commit the primary first. Only a successfully stored configuration becomes the backup.
        for name in [SETTINGS, LAST_GOOD] {
            let path = dir.join(name);
            match read_text(&path) {
                Ok(current) if current == text => continue,
                Ok(current) if name == SETTINGS => { parse(&current)?; }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) if name == LAST_GOOD && error.kind() == io::ErrorKind::InvalidData => {}
                Err(error) => return Err(error),
            }
            write_settings(&path, &text)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::System::{
        Com::CoCreateGuid,
        WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    };

    fn with_settings(test: impl FnOnce(&Path)) {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() };
        let id = unsafe { CoCreateGuid() }.unwrap().to_u128();
        let dir = std::env::temp_dir().join(format!("boniu-settings-{id:032x}"));
        fs::create_dir(&dir).unwrap();
        test(&dir);
        fs::remove_dir_all(&dir).unwrap();
        unsafe { RoUninitialize() };
    }

    #[test]
    fn settings_round_trip_and_corrupt_input() {
        with_settings(|dir| {
            assert_eq!(Config::load_with_recovery(dir), (Config::default(), "", true));
            let mut config = Config {
                mini: true, edge_hide: true, muted: true, delay_ms: 500, auto_landscape: true,
                normal_bounds: Some(RECT { left: -530, top: 16, right: -30, bottom: 760 }),
                live_bounds: Some(RECT { left: 300, top: 50, right: 1100, bottom: 500 }),
                mini_bounds: Some(RECT { left: 20, top: 25, right: 360, bottom: 625 }),
                normal_dpi: 120, live_dpi: 144, mini_dpi: 96,
                ..Default::default()
            };
            config.shortcuts[0] = None;
            config.shortcuts[4] = Shortcut::parse("Control+Shift+F9");
            config.save(dir).unwrap();
            assert_eq!(Config::load_with_recovery(dir), (config.clone(), "", true));
            config.auto_hide = false;
            config.save(dir).unwrap();
            assert_eq!(Config::load_with_recovery(dir), (config, "", true));

            let path = dir.join(SETTINGS);
            fs::write(&path, r#"{"Muted":true,"AutoHideDelayMilliseconds":123,"HideShortcut":"Ctrl+Alt+Delete",
                "MiniBounds":{"X":1e50},"NormalDpi":47,"LiveDpi":961,"MiniDpi":120.5}"#).unwrap();
            assert_eq!(Config::load_with_recovery(dir).0, Config { muted: true, ..Default::default() });
            fs::remove_file(dir.join(LAST_GOOD)).unwrap();
            fs::write(path, "{").unwrap();
            assert_eq!(Config::load_with_recovery(dir), (Config::default(), "设置文件损坏，已使用默认设置", true));
        });
    }

    #[test]
    fn delay_accepts_only_supported_steps() {
        with_settings(|dir| {
            for ms in [0, 49, 50, 100, 150, 151, 300, 500, 2950, 3000, 3050] {
                let text = format!(r#"{{"AutoHideDelayMilliseconds":{ms}}}"#);
                fs::write(dir.join(SETTINGS), text).unwrap();
                let expected = match ms { 0 | 49 | 151 | 3050 => 100, _ => ms };
                assert_eq!(Config::load_with_recovery(dir).0.delay_ms, expected, "input {ms}");
            }
        });
    }

    #[test]
    fn damaged_primary_is_preserved_and_repaired_from_last_good() {
        with_settings(|dir| {
            let config = Config { delay_ms: 750, ..Default::default() };
            config.save(dir).unwrap();
            let path = dir.join(SETTINGS);
            fs::write(&path, "{").unwrap();
            assert!(Config::default().save(dir).is_err());
            assert_eq!(Config::load_with_recovery(dir), (config.clone(), "已从备份恢复设置", true));
            let damaged = fs::read_dir(dir).unwrap().flatten()
                .find(|file| file.file_name().to_string_lossy().starts_with("settings.damaged-"))
                .unwrap();
            assert_eq!(fs::read(damaged.path()).unwrap(), b"{");
            assert_eq!(fs::read(&path).unwrap(), fs::read(dir.join(LAST_GOOD)).unwrap());
            fs::remove_file(&path).unwrap();
            assert_eq!(Config::load_with_recovery(dir), (config.clone(), "已从备份恢复设置", true));
            assert_eq!(Config::load_with_recovery(dir), (config, "", true));
        });
    }

    #[test]
    fn damaged_last_good_falls_back_to_upgrade_backup() {
        with_settings(|dir| {
            let backups = dir.join("Backups");
            fs::create_dir(&backups).unwrap();
            let saved = "\u{feff}{\"Muted\":true}";
            fs::write(backups.join(format!("settings-before-update-{:032x}.json", 1)), saved).unwrap();
            fs::write(backups.join(format!("settings-before-update-{:032x}.json", 2)), "{").unwrap();
            fs::write(dir.join(LAST_GOOD), [0xff]).unwrap();
            let config = Config { muted: true, ..Default::default() };
            assert_eq!(Config::load_with_recovery(dir), (config.clone(), "已从备份恢复设置", true));
            assert_eq!(fs::read_to_string(dir.join(SETTINGS)).unwrap(), saved);
            fs::write(dir.join(SETTINGS), vec![b' '; MAX_BYTES as usize + 1]).unwrap();
            assert_eq!(Config::load_with_recovery(dir), (config.clone(), "已从备份恢复设置", true));
            config.save(dir).unwrap();
            assert_eq!(fs::read(dir.join(SETTINGS)).unwrap(), fs::read(dir.join(LAST_GOOD)).unwrap());
        });
    }

    #[test]
    fn failed_recovery_can_retry_on_next_launch() {
        with_settings(|dir| {
            let backups = dir.join("Backups");
            fs::create_dir(&backups).unwrap();
            let saved = backups.join(format!("settings-before-update-{:032x}.json", 1));
            fs::write(&saved, r#"{"Muted":true}"#).unwrap();
            let path = dir.join(SETTINGS);
            fs::write(&path, "{").unwrap();
            let temp = path.with_extension(format!("{}.tmp", std::process::id()));
            fs::create_dir(&temp).unwrap();
            let config = Config { muted: true, ..Default::default() };
            assert_eq!(Config::load_with_recovery(dir), (config.clone(), "已读取备份，无法写回设置", false));
            fs::remove_dir(&temp).unwrap();
            assert_eq!(Config::load_with_recovery(dir), (config, "已从备份恢复设置", true));
            assert_eq!(fs::read(path).unwrap(), fs::read(saved).unwrap());
        });
    }

    #[test]
    fn temporarily_locked_primary_disables_saving() {
        with_settings(|dir| {
            let config = Config { muted: true, ..Default::default() };
            config.save(dir).unwrap();
            let path = dir.join(SETTINGS);
            fs::write(&path, "{}").unwrap();
            let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
            assert_eq!(Config::load_with_recovery(dir), (config, "设置暂时无法读取，本次暂停保存", false));
            drop(lock);
            assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        });
    }
}
