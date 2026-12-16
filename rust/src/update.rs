mod http;
mod install;
mod verify;

pub use install::{health_pending, mark_healthy, run_helper};
use std::{
    cell::{Cell, RefCell},
    sync::mpsc::{self, Receiver},
    thread,
};
use windows::{
    core::HSTRING,
    Data::Json::JsonObject,
    Win32::{
        Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, HWND, LPARAM, WPARAM},
        System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

pub const FINISHED: u32 = WM_APP + 71;
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const API: &str = "https://api.github.com/repos/LawmanMuhei/boniu/releases/latest";
const ASSET: &str = if cfg!(target_arch = "x86") {
    "BoniuMoyu-x86.exe"
} else {
    "BoniuMoyu.exe"
};
const MAX_EXE: usize = 50 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;
type Progress<'a> = &'a dyn Fn(String, Option<u8>);

fn write_error(error: std::io::Error) -> &'static str {
    use std::io::ErrorKind;
    match error.raw_os_error().map(|code| code as u32) {
        Some(code) if code == ERROR_SHARING_VIOLATION.0 || code == ERROR_LOCK_VIOLATION.0 => {
            "更新文件被占用，请稍后重试"
        }
        _ if error.kind() == ErrorKind::StorageFull => "磁盘空间不足，无法保存更新",
        _ if error.kind() == ErrorKind::PermissionDenied => "无法写入更新，请检查目录权限",
        _ => "无法写入更新，请检查磁盘空间和目录权限",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Version(u16, u16, u16);

impl Version {
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim().trim_start_matches(['v', 'V']);
        let mut parts = value.split('.');
        let mut number = || {
            let part = parts.next().unwrap_or("0");
            if !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            part.parse::<u16>().ok()
        };
        let version = Self(number()?, number()?, number()?);
        parts.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug)]
struct Candidate {
    version: Version,
    asset_url: String,
    hash_url: String,
}

enum Outcome {
    Progress(String, Option<u8>),
    Checked(Option<Candidate>),
    Ready,
}

#[derive(Default)]
pub struct Updates {
    task: RefCell<Option<Receiver<Result<Outcome>>>>,
    candidate: RefCell<Option<Candidate>>,
    status: RefCell<String>,
    percent: Cell<Option<u8>>,
    checked: Cell<bool>,
}

impl Updates {
    pub fn status(&self) -> String {
        self.status.borrow().clone()
    }

    pub fn progress(&self) -> Option<u8> {
        self.percent.get()
    }

    pub fn button(&self) -> String {
        match (self.busy(), self.available()) {
            (false, false) => "检查更新",
            (true, false) => "检查中…",
            (false, true) => "下载并安装",
            (true, true) => "下载中…",
        }
        .to_string()
    }

    pub fn busy(&self) -> bool {
        self.task.borrow().is_some()
    }

    pub fn available(&self) -> bool {
        self.candidate.borrow().is_some()
    }

    pub fn start(&self, hwnd: HWND, manual: bool) {
        #[cfg(feature = "benchmark")]
        if crate::benchmark::enabled() {
            return;
        }
        // A recovered WebView can report readiness more than once per process.
        if self.busy() || (!manual && self.checked.get()) {
            return;
        }
        self.checked.set(true);
        if !manual {
            if let Some(notice) = install::rollback_notice() {
                self.status.replace(notice.into());
                return;
            }
        }
        let download = self.candidate.borrow().clone().filter(|_| manual);
        let status = if download.is_some() {
            "正在获取 SHA-256 校验文件…"
        } else {
            "正在检查更新…"
        };
        self.status.replace(status.into());
        let (send, receive) = mpsc::channel();
        let address = hwnd.0 as usize;
        // Keep all I/O and all WinRT objects off the window's STA. The message
        // contains no pointer; an early or stale notification cannot install a file.
        let worker = thread::Builder::new().spawn(move || {
            let notify = |result| {
                if send.send(result).is_ok() {
                    unsafe {
                        let hwnd = HWND(address as _);
                        let _ = PostMessageW(Some(hwnd), FINISHED, WPARAM(0), LPARAM(0));
                    }
                }
            };
            let progress = |text, percent| notify(Ok(Outcome::Progress(text, percent)));
            let result = match download {
                Some(candidate) => install::download(&candidate, &progress).map(|()| Outcome::Ready),
                None => check().map(Outcome::Checked),
            };
            notify(result);
        });
        if worker.is_ok() {
            self.task.replace(Some(receive));
        } else {
            self.status.replace("无法启动更新任务".into());
        }
    }

    // Returns true only after the installer process was started by the UI.
    pub fn finish(&self) -> bool {
        let Some(receiver) = self.task.take() else {
            return false;
        };
        // A single paint can cover several progress updates queued during a drag.
        let result = match receiver.try_recv() {
            Ok(result) => receiver.try_iter().last().unwrap_or(result),
            Err(mpsc::TryRecvError::Empty) => {
                self.task.replace(Some(receiver));
                return false;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("更新任务中断，请重试"),
        };
        self.percent.set(None);
        let status = match result {
            Ok(Outcome::Progress(text, percent)) => {
                self.percent.set(percent);
                self.task.replace(Some(receiver));
                text
            }
            Ok(Outcome::Checked(candidate)) => {
                let status = candidate.as_ref().map_or_else(
                    || "已是最新版".to_string(),
                    |info| format!("发现新版 v{}", info.version),
                );
                self.candidate.replace(candidate);
                status
            }
            Ok(Outcome::Ready) => return true,
            Err(message) => {
                if message == http::MISSING {
                    self.candidate.take();
                }
                message.into()
            }
        };
        self.status.replace(status);
        false
    }
}

fn check() -> Result<Option<Candidate>> {
    let Some(body) = http::get_bytes(API, 2 * 1024 * 1024)? else {
        return Ok(None);
    };
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| "无法初始化更新检查")?;
    let result = parse_release(&body);
    unsafe { RoUninitialize() };
    result
}

fn parse_release(body: &[u8]) -> Result<Option<Candidate>> {
    const INVALID: &str = "更新信息格式无效";
    let text = std::str::from_utf8(body).map_err(|_| INVALID)?;
    let release = JsonObject::Parse(&HSTRING::from(text)).map_err(|_| INVALID)?;
    if release
        .GetNamedBoolean(&"draft".into())
        .map_err(|_| INVALID)?
        || release
            .GetNamedBoolean(&"prerelease".into())
            .map_err(|_| INVALID)?
    {
        return Ok(None);
    }
    let tag = release
        .GetNamedString(&"tag_name".into())
        .map_err(|_| INVALID)?
        .to_string();
    let version = Version::parse(&tag).ok_or(INVALID)?;
    if version <= Version::parse(CURRENT).ok_or(INVALID)? {
        return Ok(None);
    }
    let assets = release
        .GetNamedArray(&"assets".into())
        .map_err(|_| INVALID)?;
    let mut executable = None;
    let mut checksum = None;
    let hash_name = format!("{ASSET}.sha256");
    for index in 0..assets.Size().map_err(|_| INVALID)? {
        let asset = assets.GetObjectAt(index).map_err(|_| INVALID)?;
        let name = asset
            .GetNamedString(&"name".into())
            .map_err(|_| INVALID)?
            .to_string();
        let slot = if name.eq_ignore_ascii_case(ASSET) {
            &mut executable
        } else if name.eq_ignore_ascii_case(&hash_name) {
            &mut checksum
        } else {
            continue;
        };
        let url = asset
            .GetNamedString(&"browser_download_url".into())
            .map_err(|_| INVALID)?
            .to_string();
        // Both files must belong to the release and repository we queried.
        if url != format!("https://github.com/LawmanMuhei/boniu/releases/download/{tag}/{name}")
            || slot.is_some()
        {
            return Err("更新地址与正式版本不匹配");
        }
        *slot = Some(url);
    }
    Ok(Some(Candidate {
        version,
        asset_url: executable.ok_or("缺少当前架构的更新程序")?,
        hash_url: checksum.ok_or("缺少 SHA-256 校验文件")?,
    }))
}

#[cfg(test)]
mod tests;
