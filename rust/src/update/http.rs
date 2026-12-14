use super::{Result, API, CURRENT};
use std::{ffi::c_void, io::Write, ptr, time::Instant};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::Networking::WinHttp::*,
};

const NETWORK: &str = "更新连接失败，请检查网络后重试";
const UNTRUSTED: &str = "已拒绝不受信任的更新地址";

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
            Err(NETWORK)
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

// Only a missing release on the initial API request means there is no update.
// GitHub asset redirects have signed query strings; keep the escaped URL intact.
pub(super) fn get(url: &str, limit: usize, output: &mut dyn Write) -> Result<bool> {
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
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|_| NETWORK)?;
            WinHttpReceiveResponse(request.0, ptr::null_mut()).map_err(|_| NETWORK)?;
        }
        match request.header(WINHTTP_QUERY_STATUS_CODE)?.as_str() {
            "301" | "302" | "303" | "307" | "308" => {
                location = request.header(WINHTTP_QUERY_LOCATION)?;
                continue;
            }
            "404" if location == API => return Ok(false),
            "403" | "429" => return Err("更新请求受限，请稍后重试"),
            "200" => (),
            _ => return Err("更新服务器返回错误，请稍后重试"),
        }
        let length = request
            .header(WINHTTP_QUERY_CONTENT_LENGTH)
            .ok()
            .and_then(|s| s.parse::<u64>().ok());
        copy_limited(output, limit, length, |buffer| {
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
            .map_err(|_| NETWORK)?;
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
    mut read: impl FnMut(&mut [u8]) -> Result<usize>,
) -> Result<()> {
    const LARGE: &str = "更新文件超出大小限制";
    if length.is_some_and(|size| size > limit as u64) {
        return Err(LARGE);
    }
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
        total += size;
        output
            .write_all(&buffer[..size])
            .map_err(|_| "写入更新失败，请检查权限或磁盘空间")?;
    }
    if length.is_some_and(|size| size != total as u64) {
        return Err("下载文件不完整，请重试");
    }
    Ok(())
}
