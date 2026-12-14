mod http;
mod install;
mod verify;

pub use install::{health_pending, mark_healthy, run_helper};
use std::{
    cell::RefCell,
    sync::mpsc::{self, Receiver},
    thread,
};
use windows::{
    core::HSTRING,
    Data::Json::JsonObject,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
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
    Checked(Option<Candidate>),
    Ready,
}

#[derive(Default)]
pub struct Updates {
    task: RefCell<Option<Receiver<Result<Outcome>>>>,
    candidate: RefCell<Option<Candidate>>,
    status: RefCell<String>,
}

impl Updates {
    pub fn status(&self) -> String {
        self.status.borrow().clone()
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
        if self.busy() {
            return;
        }
        if !manual && std::env::args_os().nth(1).as_deref() == Some(install::ROLLED_BACK.as_ref()) {
            self.status.replace("上次更新未成功，已恢复旧版".into());
            return;
        }
        let download = self.candidate.borrow().clone().filter(|_| manual);
        let status = if download.is_some() {
            "正在下载并校验…"
        } else {
            "正在检查更新…"
        };
        self.status.replace(status.into());
        let (send, receive) = mpsc::channel();
        let address = hwnd.0 as usize;
        // Keep all I/O and all WinRT objects off the window's STA. The message
        // contains no pointer; an early or stale notification cannot install a file.
        let worker = thread::Builder::new().spawn(move || {
            let result = match download {
                Some(candidate) => install::download(&candidate).map(|()| Outcome::Ready),
                None => check().map(Outcome::Checked),
            };
            if send.send(result).is_ok() {
                unsafe {
                    let _ = PostMessageW(Some(HWND(address as _)), FINISHED, WPARAM(0), LPARAM(0));
                }
            }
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
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                self.task.replace(Some(receiver));
                return false;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("更新任务中断，请重试"),
        };
        let status = match result {
            Ok(Outcome::Checked(candidate)) => {
                let status = candidate.as_ref().map_or_else(
                    || "已是最新版".to_string(),
                    |info| format!("发现新版 v{}", info.version),
                );
                self.candidate.replace(candidate);
                status
            }
            Ok(Outcome::Ready) => return true,
            Err(message) => message.into(),
        };
        self.status.replace(status);
        false
    }
}

fn check() -> Result<Option<Candidate>> {
    let mut body = Vec::new();
    if !http::get(API, 2 * 1024 * 1024, &mut body)? {
        return Ok(None);
    }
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
