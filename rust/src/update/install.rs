use super::{http, verify, write_error, Candidate, Progress, Result, Version, ASSET, CURRENT};
use crate::config::{Config, LAST_GOOD};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    process::{self, Child, Command},
    thread,
    time::{Duration, SystemTime},
};
use windows::{
    core::{w, Owned, HSTRING, PWSTR},
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        Storage::FileSystem::{
            FileDispositionInfo, MoveFileExW, SetFileInformationByHandle, DELETE,
            FILE_DISPOSITION_INFO, FILE_GENERIC_WRITE, MOVEFILE_REPLACE_EXISTING,
            MOVEFILE_WRITE_THROUGH,
        },
        System::{Com::CoCreateGuid, Threading::*},
        UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
    },
};

const HEALTH: &str = "--update-health-token";
const HELPER: &str = "--update-helper";
const ROLLED_BACK: &str = "--update-rolled-back";
const INSTALL: &str = "无法准备安装，请检查目录写入权限";
const INVALID: &str = "更新助手参数错误";
const START: &str = "启动更新助手失败，请重试";
const REPLACE_ERROR: &str = "替换文件失败，请检查文件占用和权限";
const ROLLBACK_OK: &str = "新版启动失败，已恢复旧版";
const SETTINGS_ERROR: &str = "已恢复旧版，设置恢复失败，请检查备份";
const ROLLBACK_ERROR: &str = "自动回滚失败，请检查程序目录中的 .bak 备份";
const RESTART_ERROR: &str = "已恢复旧版，请手动启动";

pub(super) fn rollback_notice() -> Option<&'static str> {
    let mut args = env::args_os().skip(1);
    if args.next()? != ROLLED_BACK {
        return None;
    }
    Some(match args.next().as_deref().and_then(OsStr::to_str) {
        Some(ROLLBACK_OK) => ROLLBACK_OK,
        Some(SETTINGS_ERROR) => SETTINGS_ERROR,
        Some(REPLACE_ERROR) => REPLACE_ERROR,
        _ => "上次更新未成功，已恢复旧版，详情见更新日志",
    })
}

fn helper_path(root: &Path) -> PathBuf {
    root.join("Updates").join(format!("install-{ASSET}"))
}

fn event_name(token: &str) -> HSTRING {
    HSTRING::from(format!(r"Local\BoniuNative.Update.{token}"))
}

fn token_valid(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn health_token() -> Option<String> {
    let mut args = env::args_os().skip(1);
    if args.next()? != HEALTH {
        return None;
    }
    let token = args.next()?.into_string().ok()?;
    token_valid(&token).then_some(token)
}

pub fn health_pending() -> bool {
    health_token().is_some()
}

pub fn mark_healthy() {
    if let Some(token) = health_token() {
        report_startup(&token, &env::temp_dir());
    }
}

fn report_startup(token: &str, temp: &Path) {
    if let Ok(event) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &event_name(token)) } {
        let event = unsafe { Owned::new(event) };
        unsafe {
            let _ = SetEvent(*event);
        }
    } else {
        // The 1.x installer waits for this file before it discards its backup.
        let marker = temp.join(format!("boniu-update-{token}.healthy"));
        if let Ok(mut file) = File::create_new(marker) {
            let _ = write!(file, "{CURRENT}.0");
        }
    }
}

fn wait_child(child: &mut Child, event: HANDLE, timeout: u32) -> bool {
    let process = HANDLE(child.as_raw_handle());
    let result = unsafe { WaitForMultipleObjects(&[event, process], false, timeout) };
    if result == WAIT_OBJECT_0 && matches!(child.try_wait(), Ok(None)) {
        return true;
    }
    // The only process we can stop is our own child, never a PID from a command line.
    if child.kill().is_ok() {
        unsafe { let _ = WaitForSingleObject(process, 5000); }
    }
    false
}

// Have the OS discard a partially downloaded executable even when the app
// exits before the worker returns. Clear the disposition only after syncing.
fn delete_on_close(file: &File, delete: bool) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    }
    .map_err(|_| INSTALL)
}

pub(super) fn download(candidate: &Candidate, report: Progress<'_>) -> Result<()> {
    let body = http::get_bytes(&candidate.hash_url, 4096)?.ok_or("未找到校验文件")?;
    let hash = verify::checksum(&body)?;
    let token = format!(
        "{:032x}",
        unsafe { CoCreateGuid() }.map_err(|_| START)?.to_u128()
    );
    let target = env::current_exe().map_err(|_| INSTALL)?;
    let staged = target.with_file_name(format!(".boniu-{token}.part"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode((FILE_GENERIC_WRITE | DELETE).0)
        .open(&staged)
        .map_err(write_error)?;
    let result = (|| {
        delete_on_close(&file, true)?;
        report(format!("正在下载 v{}…", candidate.version), None);
        http::download(&candidate.asset_url, &mut file, report)?;
        file.sync_all().map_err(write_error)?;
        delete_on_close(&file, false)?;
        drop(file);
        report("正在校验 SHA-256、架构和版本…".into(), None);
        verify::executable(&staged, candidate.version, &hash)?;
        report("校验通过，正在准备安装…".into(), None);
        let helper = helper_path(&Config::directory().ok_or(INSTALL)?);
        fs::create_dir_all(helper.parent().ok_or(INSTALL)?).map_err(write_error)?;
        let helper_temp = helper.with_extension(format!("{token}.tmp"));
        save_copy(&target, &helper_temp)?;
        if let Err(error) = replace(&helper_temp, &helper) {
            let _ = fs::remove_file(helper_temp);
            return Err(error);
        }
        let event = unsafe {
            Owned::new(CreateEventW(None, false, false, &event_name(&token)).map_err(|_| START)?)
        };
        // The copy of the current (known-good) binary owns rollback. Only ask
        // the UI to close once it has opened the original process and staged file.
        let mut child = Command::new(&helper)
            .arg(HELPER)
            .arg(process::id().to_string())
            .arg(candidate.version.to_string())
            .arg(hash)
            .arg(token)
            .spawn()
            .map_err(|_| START)?;
        if !wait_child(&mut child, *event, 15_000) {
            return Err(START);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result
}

pub fn run_helper() -> bool {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(HELPER)) {
        return false;
    }
    let Some(root) = Config::directory() else {
        return true;
    };
    let status = run(&root, args.collect()).err().unwrap_or("更新成功");
    let log = root.join("logs");
    let _ = fs::create_dir_all(&log);
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log.join("update-install.log"))
    {
        let _ = writeln!(file, "{:?} {}", SystemTime::now(), status);
    }
    // There is no application window to show the failure if the old EXE could not reopen.
    if matches!(status, ROLLBACK_ERROR | RESTART_ERROR) {
        unsafe {
            MessageBoxW(None, &HSTRING::from(status), w!("波妞摸鱼更新"), MB_ICONERROR | MB_OK);
        }
    }
    true
}

fn run(root: &Path, args: Vec<OsString>) -> Result<()> {
    let [pid, version, hash, token] = args.as_slice() else {
        return Err(INVALID);
    };
    let pid = pid.to_string_lossy().parse::<u32>().map_err(|_| INVALID)?;
    let version = Version::parse(&version.to_string_lossy()).ok_or(INVALID)?;
    let token = token.to_str().filter(|t| token_valid(t)).ok_or(INVALID)?;
    let hash = hash.to_str().ok_or(INVALID)?;
    let helper = env::current_exe().map_err(|_| INVALID)?;
    if helper != helper_path(root) || version <= Version::parse(CURRENT).ok_or(INVALID)? {
        return Err(INVALID);
    }
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let old = unsafe { Owned::new(OpenProcess(access, false, pid).map_err(|_| INVALID)?) };
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            *old,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path.as_mut_ptr()),
            &mut length,
        )
    }
    .map_err(|_| INVALID)?;
    let target = PathBuf::from(OsString::from_wide(&path[..length as usize]));
    let original_hash = verify::sha256(&helper)?;
    if target == helper || verify::sha256(&target)? != original_hash {
        return Err(INVALID);
    }
    let staged = target.with_file_name(format!(".boniu-{token}.part"));
    verify::executable(&staged, version, hash)?;
    let event = unsafe {
        Owned::new(
            OpenEventW(
                EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
                false,
                &event_name(token),
            )
            .map_err(|_| INVALID)?,
        )
    };
    unsafe { SetEvent(*event) }.map_err(|_| START)?;
    if unsafe { WaitForSingleObject(*old, 30000) } != WAIT_OBJECT_0 {
        let _ = fs::remove_file(staged);
        return Err("旧版本未能在 30 秒内退出");
    }
    let result = (|| {
        // If the old process closed before consuming our ready signal, it must
        // not be mistaken for a health report from the newly installed child.
        unsafe { ResetEvent(*event) }.map_err(|_| START)?;
        verify::executable(&staged, version, hash)?;
        replace_and_check(root, &target, &staged, token, || {
            let Ok(mut child) = Command::new(&target).arg(HEALTH).arg(token).spawn() else {
                return false;
            };
            wait_child(&mut child, *event, 30000)
        })
    })();
    if let Err(reason) = result {
        let _ = fs::remove_file(staged);
        if !verify::sha256(&target).is_ok_and(|hash| hash == original_hash) {
            return Err(ROLLBACK_ERROR);
        }
        Command::new(target)
            .arg(ROLLED_BACK)
            .arg(reason)
            .spawn()
            .map_err(|_| RESTART_ERROR)?;
    }
    result
}

fn replace(source: &Path, target: &Path) -> Result<()> {
    let from = HSTRING::from(source.as_os_str());
    let to = HSTRING::from(target.as_os_str());
    for _ in 0..20 {
        if unsafe {
            MoveFileExW(
                &from,
                &to,
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .is_ok()
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(REPLACE_ERROR)
}

fn save_copy(source: &Path, copy: &Path) -> Result<()> {
    if let Err(error) = fs::copy(source, copy) {
        let _ = fs::remove_file(copy);
        return Err(write_error(error));
    }
    Ok(())
}

fn restore_settings(path: &Path, prior: Option<&Path>, temp: &Path) -> Result<()> {
    let Some(saved) = prior else {
        // A first run of the new version may have created a file the old one never had.
        return match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(SETTINGS_ERROR),
        };
    };
    save_copy(saved, temp).map_err(|_| SETTINGS_ERROR)?;
    if replace(temp, path).is_err() {
        let _ = fs::remove_file(temp);
        return Err(SETTINGS_ERROR);
    }
    Ok(())
}

pub(super) fn replace_and_check(
    root: &Path,
    target: &Path,
    staged: &Path,
    token: &str,
    healthy: impl FnOnce() -> bool,
) -> Result<()> {
    let backup = target.with_file_name(format!(".boniu-{token}.bak"));
    let settings = root.join("settings.json");
    let last_good = root.join(LAST_GOOD);
    let folder = root.join("Backups");
    let saved = folder.join(format!("settings-before-update-{token}.json"));
    let saved_good = folder.join(format!("settings-last-good-{token}.bak"));
    let had_settings = settings.try_exists().map_err(|_| INSTALL)?;
    let had_good = last_good.try_exists().map_err(|_| INSTALL)?;
    if had_settings || had_good {
        fs::create_dir_all(&folder).map_err(write_error)?;
    }
    if had_settings {
        save_copy(&settings, &saved)?;
        retain_settings_backups(&folder, &saved);
    }
    if had_good {
        save_copy(&last_good, &saved_good)?;
    }
    if let Err(error) = save_copy(target, &backup).and_then(|()| replace(staged, target)) {
        let _ = fs::remove_file(backup);
        let _ = fs::remove_file(saved_good);
        return Err(error);
    }
    if healthy() {
        let _ = fs::remove_file(backup);
        let _ = fs::remove_file(saved_good);
        return Ok(());
    }
    replace(&backup, target).map_err(|_| ROLLBACK_ERROR)?;
    let temp = root.join(format!("settings-{token}.tmp"));
    let primary = restore_settings(&settings, had_settings.then_some(saved.as_path()), &temp);
    let fallback = restore_settings(&last_good, had_good.then_some(saved_good.as_path()), &temp);
    primary.and(fallback)?;
    let _ = fs::remove_file(saved_good);
    Err(ROLLBACK_OK)
}

fn retain_settings_backups(folder: &Path, saved: &Path) {
    let Ok(files) = fs::read_dir(folder) else {
        return;
    };
    let mut older: Vec<_> = files
        .flatten()
        .filter_map(|file| {
            let name = file.file_name();
            let token = name
                .to_str()?
                .strip_prefix("settings-before-update-")?
                .strip_suffix(".json")?;
            if file.path() == saved || !token_valid(token) {
                return None;
            }
            Some((file.metadata().ok()?.modified().ok()?, file.path()))
        })
        .collect();
    older.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, path) in older.into_iter().skip(2) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_reports_to_the_waiting_installer() {
        let token = format!("{:032x}", unsafe { CoCreateGuid() }.unwrap().to_u128());
        let temp = env::temp_dir();
        let marker = temp.join(format!("boniu-update-{token}.healthy"));

        report_startup(&token, &temp);
        assert_eq!(fs::read_to_string(&marker).unwrap(), format!("{CURRENT}.0"));
        fs::remove_file(&marker).unwrap();

        let event = unsafe {
            Owned::new(CreateEventW(None, false, false, &event_name(&token)).unwrap())
        };
        report_startup(&token, &temp);
        assert_eq!(unsafe { WaitForSingleObject(*event, 0) }, WAIT_OBJECT_0);
        assert!(!marker.exists());
    }
}
