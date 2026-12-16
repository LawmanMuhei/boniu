use super::{Progress, Result, API, CURRENT, MAX_EXE};
use std::{
    ffi::c_void,
    fs::File,
    io::{Seek, Write},
    ptr, thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, Error, HSTRING, PCWSTR},
    Win32::Networking::WinHttp::*,
};

const NETWORK: &str = "更新连接失败，请检查网络后重试";
const TIMEOUT: &str = "更新请求超时，请稍后重试";
const DNS: &str = "无法解析更新服务器地址，请检查网络";
const INTERRUPTED: &str = "下载中断，请检查网络后重试";
const UNAVAILABLE: &str = "更新服务暂时不可用，请稍后重试";
const INCOMPLETE: &str = "下载文件不完整，请重试";
const UNTRUSTED: &str = "已拒绝不受信任的更新地址";
pub(super) const MISSING: &str = "找不到更新附件，请重新检查版本";

fn network_error(error: Error) -> &'static str {
    match error.code().0 as u32 & 0xffff {
        ERROR_WINHTTP_TIMEOUT => TIMEOUT,
        ERROR_WINHTTP_NAME_NOT_RESOLVED => DNS,
        ERROR_WINHTTP_CONNECTION_ERROR | ERROR_WINHTTP_RESEND_REQUEST => INTERRUPTED,
        ERROR_WINHTTP_SECURE_FAILURE | ERROR_WINHTTP_SECURE_CHANNEL_ERROR => "更新服务器安全连接失败",
        _ => NETWORK,
    }
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

impl Handle {
    fn open(value: *mut c_void) -> Result<Self> {
        if value.is_null() {
            Err(network_error(Error::from_thread()))
        } else {
            Ok(Self(value))
        }
    }

    fn header(&self, id: u32) -> Result<String> {
        let mut value = [0u16; 8192];
        let mut bytes = size_of_val(&value) as u32;
        unsafe {
            WinHttpQueryHeaders(
                self.0,
                id,
                PCWSTR::null(),
                Some(value.as_mut_ptr().cast()),
                &mut bytes,
                ptr::null_mut(),
            )
            .map_err(|_| NETWORK)?;
        }
        String::from_utf16(&value[..bytes as usize / 2]).map_err(|_| NETWORK)
    }
}

pub(super) fn address(url: &str) -> Result<(&str, &str)> {
    let rest = url.strip_prefix("https://").ok_or(UNTRUSTED)?;
    let (host, path) = rest.split_at(rest.find('/').ok_or(UNTRUSTED)?);
    let valid = url == API
        || host == "github.com"
        || host == "githubusercontent.com"
        || host.ends_with(".githubusercontent.com");
    if !valid
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        || !path
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\'))
    {
        return Err(UNTRUSTED);
    }
    Ok((host, path))
}

// Retry a transient failure once. Each attempt starts with an empty output.
fn retry<T>(progress: Option<Progress<'_>>, mut request: impl FnMut() -> Result<T>) -> Result<T> {
    match request() {
        Err(NETWORK | TIMEOUT | DNS | INTERRUPTED | UNAVAILABLE | INCOMPLETE) => {
            if let Some(report) = progress {
                report("连接中断，正在重新下载…".into(), None);
            }
            thread::sleep(Duration::from_secs(1));
            request()
        }
        result => result,
    }
}

pub(super) fn get_bytes(url: &str, limit: usize) -> Result<Option<Vec<u8>>> {
    retry(None, || {
        let mut body = Vec::new();
        Ok(get(url, limit, &mut body, None)?.then_some(body))
    })
}

pub(super) fn download(url: &str, file: &mut File, progress: Progress<'_>) -> Result<()> {
    retry(Some(progress), || {
        file.set_len(0).map_err(super::write_error)?;
        file.rewind().map_err(super::write_error)?;
        if !get(url, MAX_EXE, file, Some(progress))? {
            return Err(MISSING);
        }
        Ok(())
    })
}

// Only a missing release on the initial API request means there is no update.
// GitHub asset redirects have signed query strings; keep the escaped URL intact.
fn get(
    url: &str,
    limit: usize,
    output: &mut dyn Write,
    progress: Option<Progress<'_>>,
) -> Result<bool> {
    let started = Instant::now();
    let agent = HSTRING::from(format!("BoniuMoyu/{CURRENT}"));
    let null = PCWSTR::null();
    let session = Handle::open(unsafe {
        WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null, null, 0)
    })?;
    unsafe { WinHttpSetTimeouts(session.0, 10000, 10000, 20000, 20000) }.map_err(|_| NETWORK)?;
    let mut location = url.to_string();
    for _ in 0..6 {
        let (host, path) = address(&location)?;
        let connect =
            Handle::open(unsafe { WinHttpConnect(session.0, &HSTRING::from(host), 443, 0) })?;
        let request = Handle::open(unsafe {
            WinHttpOpenRequest(
                connect.0,
                w!("GET"),
                &HSTRING::from(path),
                null,
                null,
                ptr::null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE,
            )
        })?;
        unsafe {
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
            )
            .map_err(|_| NETWORK)?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(network_error)?;
            WinHttpReceiveResponse(request.0, ptr::null_mut()).map_err(network_error)?;
        }
        match request.header(WINHTTP_QUERY_STATUS_CODE)?.as_str() {
            "301" | "302" | "303" | "307" | "308" => {
                location = request.header(WINHTTP_QUERY_LOCATION)?;
                continue;
            }
            "404" if location == API && url == API => return Ok(false),
            "404" | "410" => return Err(MISSING),
            "403" | "429" => return Err("更新请求受限，请稍后重试"),
            "408" | "504" => return Err(TIMEOUT),
            "500" | "502" | "503" => return Err(UNAVAILABLE),
            "200" => (),
            _ => return Err("更新服务器返回错误，请稍后重试"),
        }
        let length = request
            .header(WINHTTP_QUERY_CONTENT_LENGTH)
            .ok()
            .and_then(|s| s.parse::<u64>().ok());
        copy_limited(output, limit, length, progress, |buffer| {
            if started.elapsed().as_secs() >= 180 {
                return Err("下载超时，请重试");
            }
            let mut bytes = 0;
            unsafe {
                WinHttpReadData(
                    request.0,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    &mut bytes,
                )
            }
            .map_err(network_error)?;
            Ok(bytes as usize)
        })?;
        return Ok(true);
    }
    Err("更新地址跳转次数过多")
}

pub(super) fn copy_limited(
    output: &mut dyn Write,
    limit: usize,
    length: Option<u64>,
    progress: Option<Progress<'_>>,
    mut read: impl FnMut(&mut [u8]) -> Result<usize>,
) -> Result<()> {
    const LARGE: &str = "更新文件超出大小限制";
    if length.is_some_and(|size| size > limit as u64) {
        return Err(LARGE);
    }
    if let (Some(report), Some(1..)) = (progress, length) {
        report("已下载 0%".into(), Some(0));
    }
    let mut last_report = Instant::now();
    let mut last_percent = 0;
    let mut total = 0;
    let mut buffer = [0u8; 32768];
    loop {
        let size = read(&mut buffer)?;
        if size == 0 {
            break;
        }
        if size > limit - total {
            return Err(LARGE);
        }
        output.write_all(&buffer[..size]).map_err(super::write_error)?;
        total += size;
        let Some(report) = progress else { continue };
        if last_report.elapsed() < Duration::from_millis(125) {
            continue;
        }
        if let Some(expected) = length.filter(|&size| size > 0) {
            let percent = total as u64 * 100 / expected;
            if percent > last_percent && percent < 100 {
                report(format!("已下载 {percent}%"), Some(percent as u8));
                last_percent = percent;
            }
        } else {
            report(format!("已下载 {total} 字节"), None);
        }
        last_report = Instant::now();
    }
    if length.is_some_and(|size| size != total as u64) {
        return Err(INCOMPLETE);
    }
    // Only complete the progress bar once all writes and the length check succeeded.
    if let Some(report) = progress {
        if matches!(length, Some(1..)) {
            report("已下载 100%".into(), Some(100));
        } else {
            report(format!("已下载 {total} 字节"), None);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn retry_reports_one_interruption_and_skips_permanent_errors() {
        let reports = Cell::new(0);
        let notify = |_: String, percent: Option<u8>| {
            assert_eq!(percent, None);
            reports.set(reports.get() + 1);
        };
        let mut attempts = 0;
        let result = retry(Some(&notify), || {
            attempts += 1;
            Err::<(), _>(INTERRUPTED)
        });
        assert_eq!(result, Err(INTERRUPTED));
        assert_eq!(attempts, 2);
        assert_eq!(reports.get(), 1);
        for error in [MISSING, UNTRUSTED] {
            let result = retry(Some(&notify), || {
                attempts += 1;
                Err::<(), _>(error)
            });
            assert_eq!(result, Err(error));
        }
        assert_eq!(attempts, 4);
        assert_eq!(reports.get(), 1);
    }
}
